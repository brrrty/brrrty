// The 11ty config, loaded against a recording `eleventyConfig`.
//
// The method names and which of them chain follow Eleventy 3.1.8's
// src/UserConfig.js (MIT, see NOTICE): `addPassthroughCopy` and
// `addGlobalData` return the config, every other method returns nothing.
// What Brrrty can apply is recorded; any other method or property write is
// recorded as unsupported with the config file and line, never ignored.

// [kind, engine, async] of each method that takes (name, callback).
const CONFIG_FUNCTIONS = {
  addFilter: ["filter", "all", null],
  addAsyncFilter: ["filter", "all", true],
  addLiquidFilter: ["filter", "liquid", false],
  addNunjucksFilter: ["filter", "nunjucks", null],
  addNunjucksAsyncFilter: ["filter", "nunjucks", true],
  addJavaScriptFilter: ["filter", "javascript", null],
  // 11ty: `addJavaScriptFilter` is `addJavaScriptFunction` plus a JS-template filter; same recording.
  addJavaScriptFunction: ["filter", "javascript", null],
  addShortcode: ["shortcode", "all", null],
  addAsyncShortcode: ["shortcode", "all", true],
  addLiquidShortcode: ["shortcode", "liquid", false],
  addNunjucksShortcode: ["shortcode", "nunjucks", null],
  addNunjucksAsyncShortcode: ["shortcode", "nunjucks", true],
  addJavaScriptShortcode: ["shortcode", "javascript", null],
  addPairedShortcode: ["pairedShortcode", "all", null],
  addPairedAsyncShortcode: ["pairedShortcode", "all", true],
  addPairedLiquidShortcode: ["pairedShortcode", "liquid", false],
  addPairedNunjucksShortcode: ["pairedShortcode", "nunjucks", null],
  addPairedNunjucksAsyncShortcode: ["pairedShortcode", "nunjucks", true],
  addPairedJavaScriptShortcode: ["pairedShortcode", "javascript", null],
  addTransform: ["transform", "all", null],
};

// 11ty makes its own config from what the config and its plugins registered (`TemplateConfig`'s
// `mergeConfig`) before it emits any event. What a call made later does (in a handler, or while
// pages render) follows from how that merge took the value: a plain object is copied, so what is
// added to it later is never read; a `Set`, a `Map`, or an array nothing was merged with is kept
// as it is, so it is. Every method that registers something says here which it is, unless it never
// changes a page (`HARMLESS`), and a late call of one in neither is refused by name. Read in 11ty 1.0.2, 2.0.1, 3.1.8 and 4.0.0-alpha.13, and
// probed on the first three (brrrty#1148). `ignores` and `htmlTransformer` are objects 11ty keeps,
// so they stay live too.
const REGISTERS = /^(add|set|amend)/;
// 11ty doesn't read it: the call does nothing.
const COPIED = "copied";
// 11ty reads it: the call is made as any other.
const LIVE = "live";
// 11ty reads part of it, which Brrrty doesn't follow.
const PARTLY = "partly";
const BUILT_IN_FORMATS = new Set(["liquid", "md", "njk", "html", "11ty.js", "11ty.cjs", "11ty.mjs"]);
// One of the three, or a function of the call's arguments and what the recorder knows (`late`).
const AFTER_MERGE = {
  addFilter: COPIED,
  addAsyncFilter: COPIED,
  addLiquidFilter: COPIED,
  addNunjucksFilter: COPIED,
  addNunjucksAsyncFilter: COPIED,
  addJavaScriptFilter: COPIED,
  addJavaScriptFunction: COPIED,
  addShortcode: COPIED,
  addAsyncShortcode: COPIED,
  addLiquidShortcode: COPIED,
  addNunjucksShortcode: COPIED,
  addNunjucksAsyncShortcode: COPIED,
  addJavaScriptShortcode: COPIED,
  addPairedShortcode: COPIED,
  addPairedAsyncShortcode: COPIED,
  addPairedLiquidShortcode: COPIED,
  addPairedNunjucksShortcode: COPIED,
  addPairedNunjucksAsyncShortcode: COPIED,
  addPairedJavaScriptShortcode: COPIED,
  addTransform: COPIED,
  addPreprocessor: COPIED,
  addLiquidTag: COPIED,
  addNunjucksTag: COPIED,
  addNunjucksGlobal: COPIED,
  addGlobalData: COPIED,
  addLayoutAlias: COPIED,
  // Also with `mode: "html-relative"`, kept in a `Set`: 11ty's plugin for it has read that by then.
  addPassthroughCopy: COPIED,
  addMarkdownHighlighter: COPIED,
  addTemplate: COPIED,
  addTemplateFormats: COPIED,
  setTemplateFormats: COPIED,
  setLibrary: COPIED,
  setLiquidOptions: COPIED,
  setLiquidParameterParsing: COPIED,
  setNunjucksEnvironmentOptions: COPIED,
  setNunjucksPrecompiledTemplates: COPIED,
  setFrontMatterParsingOptions: COPIED,
  setDataDeepMerge: COPIED,
  setDataFileSuffixes: COPIED,
  setDataFileBaseName: COPIED,
  setDateTimeZone: COPIED,
  setDynamicPermalinks: COPIED,
  setLayoutResolution: COPIED,
  setUseGitIgnore: COPIED,
  setInputDirectory: COPIED,
  setOutputDirectory: COPIED,
  setDataDirectory: COPIED,
  setIncludesDirectory: COPIED,
  setLayoutsDirectory: COPIED,
  // For engines 11ty 3 doesn't have: as in the config function.
  addHandlebarsHelper: LIVE,
  addHandlebarsShortcode: LIVE,
  addPairedHandlebarsShortcode: LIVE,
  setPugOptions: LIVE,
  setEjsOptions: LIVE,
  // Read from `UserConfig` itself.
  addCollection: LIVE,
  // An array, a `Set` and a `Map`.
  addUrlTransform: LIVE,
  addDateParsing: LIVE,
  addDataExtension: LIVE,
  // A `Set`, but the extensions a file is found by are read from it once, between the first two
  // events. The engine of a format is read from it when a page first needs that one, so a late
  // entry for a format 11ty has already does replace its engine.
  addExtension: ([extensions], late) => {
    if (late.event === "eleventy.config") return LIVE;
    const names = [].concat(extensions).map(String);
    // 11ty throws on an extension that was added before, and so does the method.
    if (names.some((name) => late.hasExtension(name))) return LIVE;
    return names.some((name) => BUILT_IN_FORMATS.has(name)) ? PARTLY : COPIED;
  },
  // An array per engine in a plain object: the array the config made is kept, a new one isn't seen.
  amendLibrary: ([name], late) => (late.hasAmendments(String(name).toLowerCase()) ? LIVE : COPIED),
  // 11ty skips a bundle it has. A new one gets no shortcode, but a page's `bundle` export fills it.
  addBundle: ([name], late) => (late.hasBundle(String(name)) ? COPIED : PARTLY),
  // 11ty 3 puts it in a queue it has run already, unless it is `immediate`. 11ty 2 goes on running
  // plugins as they are added, as inside another plugin; Brrrty's own versions of plugins only
  // work before the merge. 11ty 1 only has the queue.
  addPlugin: ([plugin, options], late) => {
    if (late.major === 1) return COPIED;
    if (late.major === 2) return late.isBrrrtys(plugin) ? PARTLY : LIVE;
    return options?.immediate ? LIVE : COPIED;
  },
};
// The `LIVE` ones that 11ty still reads after `beforeBuild` and `eleventy.before`, where Brrrty has
// been sent what the config gave: whether the call would be lost. The URL transforms, date parsers
// and data parsers stay here, so a handler may add to those that were sent (brrrty#1494).
const LOST_BEFORE = {
  addCollection: () => true,
  addUrlTransform: (_given, sent) => !sent.urlTransforms,
  addDateParsing: (_given, sent) => !sent.dateParsing,
  addDataExtension: ([extensions], sent) => String(extensions).split(",").some((name) => name.trim() && !sent.dataExtensions.has(name.trim())),
};
// The ones 11ty chains.
const CHAINS = new Set(["addPassthroughCopy", "addGlobalData"]);

// 11ty keeps what a transform returns as it is, writes a Buffer as its bytes, and hands the next
// transform that Buffer. Brrrty passes text between transforms, so a Buffer result becomes its
// UTF-8 text (refused when the bytes aren't valid UTF-8, which text can't hold) and the next
// transform called on exactly that text for the same output gets a Buffer again.
let bufferResult = null;
// Whether any transform has returned a Buffer (see `brrrtyTakesBuffer`).
let bufferEver = false;
// Each bundle's export key (see `addBundle`).
let bundleExportKeys;
// A Buffer's UTF-8 text, refused when the bytes aren't valid UTF-8 (text can't hold them).
function utf8Text(buf) {
  const text = buf.toString("utf8");
  if (!Buffer.from(text, "utf8").equals(buf)) {
    throw refuse("returns a Buffer that isn't valid UTF-8 text, which Brrrty can't write exactly");
  }
  return text;
}
// A transform's Buffer result: its text, remembered against the output path so the next
// transform called on exactly that text gets a Buffer again.
function bufferToText(buf, outputPath) {
  const text = utf8Text(buf);
  bufferResult = { path: outputPath, text };
  bufferEver = true;
  return text;
}
function bufferTransform(fn) {
  // A third argument `true` is Brrrty's: the page's render resolved to a Buffer no layout wrapped,
  // which 11ty hands the page's first transform as it is. 11ty passes two arguments.
  const wrapped = function (content, outputPath, pageBuffer) {
    const buffered = pageBuffer === true || (bufferResult !== null && bufferResult.path === outputPath && bufferResult.text === content);
    bufferResult = null;
    const done = (r) => (Buffer.isBuffer(r) ? bufferToText(r, outputPath) : r);
    const r = fn.call(this, buffered ? Buffer.from(content, "utf8") : content, outputPath);
    return r && typeof r.then === "function" ? r.then(done) : done(r);
  };
  // A refusal names the function the user wrote, not this wrapper.
  Object.defineProperty(wrapped, "brrrtyUserFn", { value: fn });
  // For `touchesNoState`. Pages overlap, so another page's transform may have taken or replaced
  // the Buffer this call would get when a replay runs the page alone: once any transform has
  // returned one, no transform call counts as free of state.
  Object.defineProperty(wrapped, "brrrtyTakesBuffer", { value: (content, outputPath, pageBuffer) => pageBuffer === true || bufferEver });
  return wrapped;
}

// 11ty hands a Nunjucks async filter a Node-style `callback(err, result)` as its
// last argument, and Nunjucks waits for that callback whatever the filter
// returns. Wrap it as a promise-returning function. A rejected promise from the
// filter still rejects; a fulfilled one only gives the result when the filter
// takes no callback parameter (an `async function (v, cb)` resolves `undefined`
// long before its callback fires).
function withCallback(fn) {
  const wrapped = function (...args) {
    return new Promise((resolve, reject) => {
      const r = fn.call(this, ...args, (err, v) => (err ? reject(err) : resolve(v)));
      if (r && r.then) r.then(fn.length <= args.length ? resolve : () => {}, reject);
    });
  };
  Object.defineProperty(wrapped, "brrrtyUserFn", { value: fn });
  return Object.defineProperty(wrapped, "name", { value: fn.name });
}

// Directory setters, by the `dir` key they set.
const CONFIG_DIRS = {
  setInputDirectory: "input",
  setOutputDirectory: "output",
  setDataDirectory: "data",
  setIncludesDirectory: "includes",
  setLayoutsDirectory: "layouts",
};

// Properties a config reads that are not methods.
const CONFIG_PROPS = new Set(["dir", "pathPrefix", "logger", "plugins", "events", "directories", "errorReporting", "templateHandling"]);

// Where the config (or a module it calls) called from: the first stack
// frame in a file, as `path:line` from the site's root.
function configPlace() {
  const lines = String(new Error().stack).split("\n").slice(1);
  for (const line of lines) {
    const m = /(?:\(|at )((?:file:\/\/)?\/[^()]*?):(\d+):\d+\)?$/.exec(line);
    if (!m || m[1].endsWith("[eval1]") || m[1].endsWith("brrrty-worker-source.mjs")) continue;
    const file = m[1].startsWith("file://") ? fileURLToPath(m[1]) : m[1];
    return `${relFile(file)}:${m[2]}`;
  }
  return "the config";
}

// The site's own 11ty: `{ dir, version, esm }`, or null. Not a read of the site's code, so it isn't
// recorded as one.
let siteEleventyFound;
function siteEleventy() {
  if (siteEleventyFound !== undefined) return siteEleventyFound;
  siteEleventyFound = null;
  try {
    // The package's folder: its main file may be in a folder below it.
    let dir = path.dirname(requireHere.resolve("@11ty/eleventy"));
    while (!fs.existsSync(path.join(dir, "package.json")) && path.dirname(dir) !== dir) dir = path.dirname(dir);
    const { version, type } = JSON.parse(readFileRaw(path.join(dir, "package.json"), "utf8"));
    siteEleventyFound = { dir, version: String(version), esm: type === "module" };
  } catch {}
  return siteEleventyFound;
}

// With no 11ty installed, the latest's way.
function eleventyMajor() {
  return parseInt(siteEleventy()?.version, 10) || 3;
}

// The one way to ask whether the site's code replaced a method of a class of its installed 11ty
// (`src/<name>.js`): the replacement, or undefined. Only a copy of 11ty the site's code has loaded
// can be changed, and asking doesn't load one. It may have been loaded by `require()` or `import`,
// and be CommonJS (the class is the exports) or an ES module (the class is the default export).
function replacedMethod(name, method) {
  const file = eleventyFile(name);
  if (!file || !eleventyFileSeen(file)) return;
  try {
    const m = requireHere(file);
    return replacedOn(m?.default ?? m, file, method);
  } catch {}
}

// The same where the answer can wait, so an ES module 11ty is imported, which works where
// `require()` of one doesn't. Without load hooks the inspector says whether the site's code imported
// it; where that can't be asked, this may load it.
async function replacedMethodEvenUnseen(name, method) {
  const file = eleventyFile(name);
  if (!file) return;
  if (!siteEleventy().esm) return replacedMethod(name, method);
  if (!eleventyFileSeen(file)) {
    if (loadHooks) return;
    // Listing the scripts takes 50 ms, so it isn't done where the `require` cache rules them out.
    if (!eleventyLikely() && (classNeedsRequired(name, file) || (scriptsLoaded() && !loadedModules.has(file)))) return;
  }
  try {
    return replacedOn((await import(pathToFileURL(file).href)).default, file, method);
  } catch {}
}

function eleventyFile(name) {
  const found = siteEleventy();
  return found && path.join(found.dir, "src", `${name}.js`);
}

function eleventyFileSeen(file) {
  return Boolean(requireHere.cache[file]) || (loadHooks && reads.has(file));
}

// 11ty's own method is in its file, word for word; a replacement isn't, however it is spelled. One
// the class only inherits is not a replacement on it.
function replacedOn(Class, file, method) {
  const proto = Class?.prototype;
  if (!proto || !Object.hasOwn(proto, method)) return;
  const fn = proto[method];
  return typeof fn === "function" && !readFileRaw(file, "utf8").includes(Function.prototype.toString.call(fn)) ? fn : undefined;
}

// Whether a package that 11ty 3 always loads, and nothing else uses, is in the `require` cache. Then
// 11ty is loaded, and importing it costs nothing, where the inspector would list all its scripts. If
// something else did load it, 11ty is loaded for nothing: that takes time and changes no answer.
function eleventyLikely() {
  return Object.keys(requireHere.cache).some((file) => /[\\/]node_modules[\\/]@11ty[\\/]recursive-copy[\\/]/.test(file));
}

// Whether 11ty's `Eleventy` class can't be there unless `eleventyLikely()`: its file imports,
// directly or through others, a file that imports the CommonJS `@11ty/recursive-copy`, and an ES
// module's imports run before it does. Read from the installed 11ty, since which files lie between
// differs by version. Only for this class: other files of 11ty can be imported without the package.
function classNeedsRequired(name, file) {
  if (name !== "Eleventy") return false;
  const queue = [file];
  const seen = new Set(queue);
  try {
    // A queue that grows while it is walked: nearest imports first.
    for (const from of queue) {
      for (const [, to] of readFileRaw(from, "utf8").matchAll(/^import\s[^;'"]*?from\s*["']([^"']+)["']/gm)) {
        if (to === "@11ty/recursive-copy") return isCommonJsPackage(createRequire(from).resolve(to));
        const next = to.startsWith(".") && path.resolve(path.dirname(from), to);
        if (next && !seen.has(next)) {
          seen.add(next);
          queue.push(next);
        }
      }
    }
  } catch {}
  return false;
}

// Whether the entry file of a package, as `require` resolves it, is CommonJS, so that importing it
// puts it in the `require` cache.
function isCommonJsPackage(entry) {
  if (entry.endsWith(".mjs")) return false;
  if (entry.endsWith(".cjs")) return true;
  return JSON.parse(readFileRaw(path.join(path.dirname(entry), "package.json"), "utf8")).type !== "module";
}

// Whether the site's code has loaded a file of the installed `@11ty/eleventy`. Without load hooks
// that is in the `require` cache for an 11ty that is CommonJS, and the inspector says it of an ES
// module; where that can't be asked, yes.
function eleventyLoaded() {
  const found = siteEleventy();
  if (!found) return false;
  const inIt = (file) => file.startsWith(found.dir + path.sep) && /\.[cm]?js$/.test(file);
  if (loadHooks) return [...reads].some(inIt);
  if (Object.keys(requireHere.cache).some(inIt) || (found.esm && eleventyLikely())) return true;
  return found.esm && (!scriptsLoaded() || [...loadedModules].some(inIt));
}

// The render plugin function(s) the installed `@11ty/eleventy` exports, if it can be loaded. The
// site can only hold one of them once it has loaded the package itself, so until then there are
// none, and the worker doesn't load it: that takes time and runs code the site didn't ask for.
const NO_EXPORTS = { render: new Set(), i18n: new Set(), serverless: new Set() };
let eleventyExports;
function eleventyPackageExports() {
  if (!eleventyExports) {
    if (!eleventyLoaded()) return NO_EXPORTS;
    eleventyExports = { render: new Set(), i18n: new Set(), serverless: new Set() };
    try {
      const m = requireHere("@11ty/eleventy");
      for (const k of ["EleventyRenderPlugin", "RenderPlugin"]) {
        if (m && typeof m[k] === "function") eleventyExports.render.add(m[k]);
      }
      if (m && typeof m.EleventyI18nPlugin === "function") eleventyExports.i18n.add(m.EleventyI18nPlugin);
      if (m && typeof m.EleventyServerlessBundlerPlugin === "function") eleventyExports.serverless.add(m.EleventyServerlessBundlerPlugin);
    } catch {}
  }
  return eleventyExports;
}

// 11ty 2.x's i18n plugin: the package's own `EleventyI18nPlugin` export, with no `eleventyPackage`
// (3.x's has one, and is also exported).
function i18nOf2x(fn) {
  return eleventyPackageExports().i18n.has(fn) && fn.eleventyPackage === undefined;
}

// The Brrrty-native name of 11ty 3.1.8's built-in plugins (src/Plugins/IdAttributePlugin.js,
// HtmlBasePlugin.js and InputPathToUrl.js), told by function name and the source each has; null for any other.
function nativePlugin(fn) {
  let src;
  try {
    src = Function.prototype.toString.call(fn);
  } catch {
    return null;
  }
  // 11ty 2.x gives its plugins no `eleventyPackage`: the render plugin is the `@11ty/eleventy`
  // package's own `EleventyRenderPlugin` (3.x also `RenderPlugin`) export.
  // Without load hooks, asking whether an 11ty 3 is loaded takes about 10 ms, so not for a plugin
  // whose source rules it out.
  const asks = loadHooks || !siteEleventy()?.esm || src.includes("tagNameFile");
  if (asks && eleventyPackageExports().render.has(fn)) return "render";
  // Likewise 11ty 2.x's i18n plugin (`EleventyPlugin`, no `eleventyPackage`), by its body.
  if (src.includes("__locale_page_resolved") && i18nOf2x(fn)) return "i18n";
  // The posthtml plugin's name is a module-level const, so match what its body has.
  if (fn.name === "IdAttributePlugin" && src.includes("[id],h1,h2,h3,h4,h5,h6") && src.includes("checkDuplicates")) return "idattribute";
  // Not by function name or event name: 11ty 4.x (Build Awesome) renamed both. The package
  // path each plugin carries as `eleventyPackage` and a body signature hold in 3.x and 4.x.
  const pkg = fn.eleventyPackage;
  if (src.includes("the `pathToUrl` Transform") && /contentmap/i.test(src) && pkg === "@11ty/eleventy/inputpath-to-url-transform-plugin") return "inputpathtourl";
  if (pkg === "@11ty/eleventy/render-plugin" && src.includes("_renderStringShortcodeFn") && src.includes("tagNameFile")) return "render";
  if (pkg === "@11ty/eleventy/html-base-plugin" && src.includes("addPathPrefixToFullUrl")) return "htmlbase";
  if (fn.name === "eleventyI18nPlugin" && fn.eleventyPackage === "@11ty/eleventy/i18n-plugin" && src.includes("__locale_page_resolved")) return "i18n";
  return null;
}

// The handlers of 11ty 1.x and 2.x's `EleventyServerlessBundlerPlugin` that only write into its
// `functionsDir`, and redirects into `netlify.toml`, never into the output folder. Brrrty doesn't
// run them (its `before`, `after` and `directories` handlers run as any others do, and its `env`
// one, which makes the folder that the `directories` one writes into, is run for it alone).
const SERVERLESS_SKIPPED = new Set(["eleventy.globalDataFiles", "eleventy.dataFiles", "eleventy.serverlessUrlMap"]);

// eleventy-plugin-og-image 4, told by its body: its `eleventy.before` handler makes the folder its
// shortcode writes images to (earlier versions make it in the shortcode).
function makesImageFolder(fn) {
  const src = Function.prototype.toString.call(fn);
  return /["']ogImage["']/.test(src) && src.includes("fs.mkdir(mergedOptions.outputDir");
}

const HIGHLIGHT_KEYS = ["lineSeparator", "alwaysWrapLineHighlights", "preAttributes", "codeAttributes", "trim", "templateFormats"];
// The syntaxhighlight plugin versions Brrrty has its own copy of, by exact version (as
// `Options::for_version` in `brrrty-core`): the options each reads, and whether it loads Prism's
// diff plugin only at some `diff-` block, which makes `diff` code depend on page order, and whether
// `diff-` is part of the language's name to it (it loads nothing for `diff-yaml`).
const HIGHLIGHT_VERSIONS = {
  // 2.0 reads only `templateFormats`. Its Liquid tag writes its code empty with liquidjs 9 and
  // later (11ty 1.0 and later), which is what Brrrty's version does; with 11ty 0.x Brrrty
  // refuses the tag. Brrrty also has Prism 1.23.0's grammars, which 2.0 sites are locked to.
  "2.0.3": { reads: ["templateFormats"], lazyDiffPlugin: false, noDiffLanguages: true, prism: /^1\.(?:23\.0$|29\.|30\.)/ },
  // 2.0 and 3.2 allow Prism from 1.15 and 1.26; Brrrty's grammars are 1.30's, which 1.29 shares.
  "3.2.2": { reads: HIGHLIGHT_KEYS, lazyDiffPlugin: true, prism: /^1\.(?:29|30)\./ },
  "4.2.0": { reads: HIGHLIGHT_KEYS, lazyDiffPlugin: true },
  "5.0.0": { reads: [...HIGHLIGHT_KEYS, "errorOnInvalidLanguage"], lazyDiffPlugin: true },
  "5.0.1": { reads: [...HIGHLIGHT_KEYS, "errorOnInvalidLanguage", "languages"], lazyDiffPlugin: false },
  "5.0.2": { reads: [...HIGHLIGHT_KEYS, "errorOnInvalidLanguage", "languages"], lazyDiffPlugin: false },
};

// `options` without the ones the installed version of `pkg` ignores (a later version reads them).
function optionsRead(pkg, options) {
  if (!options || typeof options !== "object" || Array.isArray(options)) return options;
  // eleventy-plugin-bundle 3 (`eleventy.bundle.js` `normalizeOptions`, `eleventy.pruneEmptyBundles.js`)
  // reads these keys and no other.
  if (pkg.native === "bundle" && bundleMajor(pkg.version) === 3) {
    return Object.fromEntries(Object.entries(options).filter(([k]) => BUNDLE_3_READS.includes(k)));
  }
  const version = pkg.versions && Object.hasOwn(pkg.versions, pkg.version) ? pkg.versions[pkg.version] : null;
  if (!version) return options;
  return Object.fromEntries(Object.entries(options).filter(([k]) => version.reads.includes(k) || !pkg.keys.includes(k)));
}
const BUNDLE_3_READS = ["bundles", "toFileDirectory", "transforms", "hoistDuplicateBundlesFor", "bundleExportKey", "force", "pruneEmptySelector"];

// Brrrty's own versions of two npm plugins, and the versions each is byte-identical for.
// `addPlugin(fn, options)` is told apart by comparing `fn` with the package's exports, found
// from the config's folder up (the package the config imported), not by its source.
const NATIVE_PACKAGES = {
  "@11ty/eleventy-plugin-rss": { native: "rss", tested: "3", ok: (v) => /^3\./.test(v) || v === "2.0.4", keys: ["type", "outputPath", "inputPath", "collection", "metadata", "templateData", "stylesheet", "script"] },
  "@11ty/eleventy-plugin-syntaxhighlight": { native: "syntaxhighlight", tested: "2.0.3, 3.2.2, 4.2.0 and 5.0.0 to 5.0.2", ok: (v) => Object.hasOwn(HIGHLIGHT_VERSIONS, v), versions: HIGHLIGHT_VERSIONS, keys: [...new Set(Object.values(HIGHLIGHT_VERSIONS).flatMap((v) => v.reads))] },
  // 11ty core adds this plugin itself with no bundles; a user's own call adds the defaults, which Brrrty runs natively.
  "@11ty/eleventy-plugin-bundle": { native: "bundle", tested: "1.0.2+, 3", ok: (v) => bundleMajor(v) !== null, keys: ["hoistDuplicateBundlesFor"] },
};

// The one decision on which eleventy-plugin-bundle Brrrty emulates: 1 (1.0.2 and later; 1.0.0 and
// 1.0.1 have no hoisting and write an empty file for an empty bucket), 3, or null (unknown).
// The top-level gate, the nested copy and the `v1` flag all ask this.
function bundleMajor(version) {
  if (/^3\./.test(version)) return 3;
  if (/^1\.0\.(?:[2-9]|\d{2,})(?!\d)/.test(version) || /^1\.(?:[1-9]\d*)\./.test(version)) return 1;
  return null;
}

// True when every key of HtmlBasePlugin's options holds a value it can default to (`baseHref` is
// the `pathPrefix`: `runPlugins` checks it).
function htmlBaseDefaults(options) {
  if (typeof options !== "object" || Array.isArray(options)) return false;
  return Object.entries(options).every(([k, v]) => (k === "baseHref" && typeof v === "string") || (k === "extensions" && v === "html"));
}

function holdsFunction(v, seen = new Set()) {
  if (typeof v === "function") return true;
  if (!v || typeof v !== "object" || seen.has(v)) return false;
  seen.add(v);
  return Object.values(v).some((x) => holdsFunction(x, seen));
}

// The globs of `getFilteredByGlob`, as 11ty 3.1.8 matches them (picomatch 4, `dot` and `nocase`),
// read from the project root. Mirrors `brrrty-core/src/glob.rs`: `*`, `?`, `**` as a whole
// folder name and literal ASCII text; anything else is refused rather than guessed.
function compileGlob(glob) {
  if (/[\x01\x02]/.test(glob)) throw new Error(`the glob \`${glob}\` has a control character`);
  const expanded = expandBraces(glob);
  if (expanded.length > 1 || expanded[0] !== glob) {
    const alts = expanded.map((g) => compileGlob1(glob, g));
    return (inputPath) => alts.some((m) => m(inputPath));
  }
  return compileGlob1(glob, glob);
}

// `{a,b}` alternatives (not nested, no ranges, empty and `/` alternatives are fine) as one plain glob each; mirrors
// `expand_braces` in `brrrty-core/src/glob.rs`.
function expandBraces(glob) {
  const refuse = (why) => {
    throw new Error(`the glob \`${glob}\` ${why}; Brrrty supports \`*\`, \`?\`, \`**\`, literal ASCII text and \`{a,b}\` alternatives in globs, read from the project root. It doesn't support anything else yet`);
  };
  let out = [""];
  let rest = glob;
  for (let open; (open = rest.indexOf("{")) >= 0; ) {
    const before = rest.slice(0, open);
    const after = rest.slice(open + 1);
    const close = after.indexOf("}");
    if (close < 0) refuse("has a `{` with no closing `}`");
    const body = after.slice(0, close);
    if (body.includes("{")) refuse("has braces inside braces, which Brrrty doesn't support");
    const parts = body.split(",");
    // One name in braces is text to picomatch: `\x01` and `\x02` stand for the braces.
    if (parts.length < 2 && body !== "" && !body.includes("/") && !body.includes("..")) {
      out = out.map((o) => `${o}${before}\x01${body}\x02`);
      rest = after.slice(close + 1);
      continue;
    }
    if (parts.length < 2) refuse("has braces without a comma that Brrrty doesn't support (a range, empty braces or a `/`)");
    if (parts.some((p) => p.includes(".."))) refuse("has a `..` alternative in braces, which Brrrty doesn't support");
    if (out.length * parts.length > 256) refuse("has too many brace alternatives");
    out = out.flatMap((o) => parts.map((p) => o + before + p));
    rest = after.slice(close + 1);
  }
  return out.map((o) => o + rest);
}

// One brace-free glob (`expanded`), named `glob` in messages.
function compileGlob1(glob, expanded) {
  const refuse = (why) => {
    throw new Error(`the glob \`${glob}\` ${why}; Brrrty supports \`*\`, \`?\`, \`**\` and literal ASCII text in globs, read from the project root. It doesn't support anything else yet`);
  };
  if (expanded === "." || expanded === "..") refuse("names a folder, which matches no page");
  if (expanded.startsWith("/")) refuse("is absolute, which matches no page");
  if (expanded.startsWith("../")) refuse("starts with `../`, which matches no page");
  const rest = expanded.startsWith("./") ? expanded.slice(2) : expanded;
  if (rest === "") refuse("matches no page");
  let segments = [];
  for (const part of rest.split("/")) {
    if (part === "") refuse("has an empty folder name (`//`, or a `/` at the end)");
    if (part === "." || part === "..") refuse("has a `.` or `..` folder name");
    if (part === "**") {
      segments.push("**");
      continue;
    }
    if (part.includes("**")) refuse("has `**` inside a name, not as a whole folder name");
    const tokens = [];
    const chars = [...part];
    for (let i = 0; i < chars.length; ) {
      const c = chars[i++];
      if (c === "\x01") tokens.push("{");
      else if (c === "\x02") tokens.push("}");
      else if (c === "*") tokens.push("*");
      else if (c === "?") tokens.push("?");
      else if (c === "!" && chars[i] === "(") {
        const len = chars.slice(i).indexOf(")");
        if (len < 0) refuse("has a `!(` with no closing `)`");
        const alts = chars.slice(i + 1, i + len).join("").split("|");
        if (alts.some((a) => a === "" || ![...a].every((x) => /^[A-Za-z0-9 \-_.~$^+%=#,&';]$/.test(x)))) {
          refuse("has a `!(...)` whose alternatives aren't literal ASCII text, which Brrrty doesn't support");
        }
        tokens.push({ not: alts.map((a) => [...a].map((x) => x.toLowerCase())) });
        i += len + 1;
      } else if (/^[A-Za-z0-9 \-_.~$^+%=#,&';]$/.test(c)) tokens.push(c.toLowerCase());
      else if (c.charCodeAt(0) > 127) refuse("has a non-ASCII character, which picomatch matches its own way");
      else refuse(`uses \`${c}\`, which Brrrty doesn't support`);
    }
    segments.push(tokens);
  }
  let run = 0;
  while (run < segments.length && segments[segments.length - 1 - run] === "**") run++;
  const before = segments.length - run;
  if (run > 0 && before > 0 && Array.isArray(segments[before - 1]) && segments[before - 1].includes("*")) {
    segments = segments.slice(0, before);
    segments.push("**+");
  }
  // One name against its tokens, by UTF-16 unit; `?` is one unit, letters match in any ASCII case.
  const nameMatches = (tokens, name) => {
    let t = 0, n = 0, star = null;
    const unit = (tok, u) => tok === "?" || (u < 128 && String.fromCharCode(u).toLowerCase() === tok);
    while (n < name.length) {
      if (t < tokens.length && tokens[t] !== "*" && unit(tokens[t], name.charCodeAt(n))) {
        t++;
        n++;
      } else if (t < tokens.length && tokens[t] === "*") {
        star = [t, n];
        t++;
      } else if (star) {
        t = star[0] + 1;
        n = star[1] + 1;
        star = [star[0], star[1] + 1];
      } else return false;
    }
    return tokens.slice(t).every((x) => x === "*");
  };
  const walk = (si, parts, pi) => {
    if (si === segments.length) return pi === parts.length;
    const seg = segments[si];
    if (seg === "**") {
      for (let skip = pi; skip <= parts.length; skip++) if (walk(si + 1, parts, skip)) return true;
      return false;
    }
    if (seg === "**+") return pi < parts.length;
    if (pi >= parts.length) return false;
    if (seg.some((t) => typeof t === "object")) return nameWithNot(seg, parts[pi], si === segments.length - 1, () => walk(si + 1, parts, pi + 1));
    return nameMatches(seg, parts[pi]) && walk(si + 1, parts, pi + 1);
  };
  // A name with `!(a|b)` in it, by backtracking; `then` looks at the folders after it, as picomatch's
  // `(?!(?:a|b)$)[^/]*?` does: a prefix test, or equality when the `)` ends the glob.
  const nameWithNot = (tokens, name, last, then) => {
    const go = (tokens, n) => {
      if (tokens.length === 0) return n === name.length && then();
      const [tok, ...rest] = tokens;
      if (tok === "*") {
        for (let i = n; i <= name.length; i++) if (go(rest, i)) return true;
        return false;
      }
      if (typeof tok === "object") {
        const atEnd = last && rest.length === 0;
        const left = name.slice(n).replace(/[A-Z]/g, (c) => c.toLowerCase()); // ASCII only: `İ` and the Kelvin sign must not fold
        if (tok.not.some((alt) => { const a = alt.join(""); return atEnd ? left === a : left.startsWith(a); })) return false;
        for (let i = n; i <= name.length; i++) if (go(rest, i)) return true;
        return false;
      }
      if (n >= name.length) return false;
      const u = name.charCodeAt(n);
      return (tok === "?" || (u < 128 && String.fromCharCode(u).toLowerCase() === tok)) && go(rest, n + 1);
    };
    return go(tokens, 0);
  };
  return (inputPath) => walk(0, String(inputPath).replace(/^\.\//, "").split("/"), 0);
}

// The version of the `prismjs` the package at `packageJson` loads.
function installedPrism(packageJson) {
  try {
    const found = createRequire(fs.realpathSync(packageJson)).resolve("prismjs/package.json");
    return String(JSON.parse(fs.readFileSync(found, "utf8")).version);
  } catch {
    return "unknown";
  }
}

// The version of the `@11ty/eleventy` installed above `dir`, or null.
function installedEleventy(dir) {
  for (let d = dir; ; d = path.dirname(d)) {
    try {
      return String(JSON.parse(fs.readFileSync(path.join(d, "node_modules", "@11ty/eleventy", "package.json"), "utf8")).version);
    } catch {
      if (path.dirname(d) === d) return null;
    }
  }
}

// `{ name, version, native, kind, tested, ok }` when `fn` is an export of one of the
// NATIVE_PACKAGES installed above `dir`, else null.
const packageCache = new Map();
async function loadPackages(dir) {
  for (const name of Object.keys(NATIVE_PACKAGES)) {
    if (!packageCache.has(name)) {
      let found = null;
      try {
        for (let d = dir; ; d = path.dirname(d)) {
          const pj = path.join(d, "node_modules", name, "package.json");
          if (fs.existsSync(pj)) {
            const json = JSON.parse(fs.readFileSync(pj, "utf8"));
            let main = json.main || "index.js";
            const dot = json.exports && (json.exports["."] ?? json.exports);
            const pick = (e) => (typeof e === "string" ? e : e && typeof e === "object" ? pick(e.import ?? e.default ?? e.require) : null);
            if (typeof pick(dot) === "string") main = pick(dot);
            const entry = path.resolve(path.dirname(pj), main);
            found = { version: String(json.version), mod: await dynamicImportAbsolutePath(entry, dataType(entry)) };
            if (NATIVE_PACKAGES[name].native === "syntaxhighlight") {
              found.prism = installedPrism(pj);
              found.prismRequire = createRequire(fs.realpathSync(pj));
              found.eleventy = installedEleventy(dir);
            }
            break;
          }
          if (path.dirname(d) === d) break;
        }
      } catch {
        found = null;
      }
      packageCache.set(name, found);
    }
  }
}

// Which native package `fn` is (after `loadPackages`), or null.
function packageOf(fn) {
  for (const [name, info] of Object.entries(NATIVE_PACKAGES)) {
    const f = packageCache.get(name);
    if (!f) continue;
    const mod = f.mod;
    const def = mod && (mod.default ?? mod);
    let kind = null;
    if (info.native === "rss") {
      if (mod.feedPlugin === fn || (def && def.feedPlugin === fn)) kind = "feed";
      else if (def === fn || mod.rssPlugin === fn || mod.default === fn) kind = "filters";
    } else if (def === fn || mod === fn || (typeof def?.configFunction === "function" && def.configFunction === fn)) {
      // Plugin 4's export is `{ initArguments, configFunction }`; `addPlugin` passes the function on.
      kind = "plugin";
    }
    if (kind) return { name, version: f.version, prism: f.prism, prismRequire: f.prismRequire, eleventy: f.eleventy, kind, ...info };
  }
  // A copy nested under another plugin's `node_modules` (eleventy-plugin-webc 0.11 nests bundle
  // 1.x) is not the package found above the config; it tags itself with its package name. Its
  // version is read from its source: 1.0.2+ is CommonJS, never calls `addBundle`, and its
  // `normalizeOptions({})` has a `hoistDuplicateBundlesFor` list (1.0.0/1.0.1 don't); any other
  // copy is reported as unknown, so it refuses.
  if (typeof fn === "function" && fn.eleventyPackage === "@11ty/eleventy-plugin-bundle" && fn.name === "eleventyBundlePlugin") {
    const info = NATIVE_PACKAGES[fn.eleventyPackage];
    let v1 = false;
    try {
      v1 = typeof fn.normalizeOptions === "function" && !Function.prototype.toString.call(fn).includes("addBundle") && Array.isArray(fn.normalizeOptions({})?.hoistDuplicateBundlesFor);
    } catch {}
    return { name: fn.eleventyPackage, version: v1 ? "1.0.2+" : "unknown (a nested copy that is not 1.0.2+)", kind: "plugin", ...info };
  }
  return null;
}

// 11ty's `HtmlTransformer._getPosthtmlInstance` + `process` for the posthtml plugins the
// config added (`entries`, already in 11ty's order): `plugin(Object.assign({}, context,
// options))` for each, with the `posthtml` that `@11ty/eleventy` resolves.
let posthtmlModule;
function loadPosthtml() {
  if (posthtmlModule === undefined) {
    let loaded;
    try {
      const eleventyDir = path.dirname(requireHere.resolve("@11ty/eleventy"));
      loaded = createRequire(path.join(eleventyDir, "brrrty-resolve.js"))("posthtml");
    } catch {
      loaded = requireHere("posthtml");
    }
    posthtmlModule = loaded && loaded.default ? loaded.default : loaded;
  }
  return posthtmlModule;
}
async function runPosthtml(html, context, entries) {
  const inst = loadPosthtml()();
  const images = imagePass(entries);
  if (images !== null) {
    let files = null;
    S().imagePass = true;
    S().imageMisses = [];
    inst.use((tree) => {
      files = imagesIn(tree, images, context.page.inputPath);
    });
    inst.use(entries[0].fn(Object.assign({}, context)));
    const { html: made } = await inst.process(html, {});
    S().imageOnly = imagePassEnded(images, files);
    return made;
  }
  for (const { fn, options } of entries) inst.use(fn(Object.assign({}, context, options)));
  const result = await inst.process(html, {});
  return result.html;
}

// Whether a fence in `source` names the language `name` (before any `/` and line numbers).
function fenceNames(source, name) {
  for (const [, word] of source.matchAll(/(?:`{3,}|~{3,})[ \t]*([^\s`]+)/g)) {
    if (word.split("/")[0] === name) return true;
  }
  return false;
}

// Prism's own list of its languages, and `idOf`: the one that a name given to the plugin stands for.
function prismComponents({ prismRequire, versions, version }) {
  let languages;
  try {
    ({ languages } = prismRequire("prismjs/components.json"));
  } catch {
    languages = { yaml: { alias: "yml" }, markdown: { alias: "md", optional: "yaml" } };
  }
  const known = new Map();
  for (const [id, { alias }] of Object.entries(languages)) for (const a of [alias ?? []].flat()) known.set(a, id);
  const idOf = (name) => (Object.hasOwn(languages, name) ? name : known.get(name));
  const named = (name) => {
    const plain = versions[version].noDiffLanguages ? name : name.replace(/^diff-/, "");
    return idOf(plain === "njk" || plain === "nunjucks" ? "jinja2" : plain);
  };
  // What `PrismLoader` loads for the language `id`: what it requires, and itself.
  const loads = (id, found = new Set()) => {
    if (id === undefined || found.has(id) || !Object.hasOwn(languages, id)) return found;
    for (const r of [languages[id].require ?? []].flat()) loads(r, found);
    return found.add(id);
  };
  return { languages, idOf, named, loads };
}

// What Prism's loader loads again after each language, if it is there by then: `{ id: [ids] }`, with
// only what can lead to Markdown. As in its `dependencies.js`: the languages that one modifies, and
// those that depend on it in any way, directly or not.
function markdownReloads({ languages }) {
  const ids = Object.keys(languages).filter((id) => id !== "meta");
  const listed = (id, ...kinds) => kinds.flatMap((kind) => languages[id]?.[kind] ?? []);
  const needs = new Map();
  const needsOf = (id) => {
    let all = needs.get(id);
    if (all !== undefined) return all;
    needs.set(id, (all = new Set()));
    for (const d of listed(id, "require", "optional", "modify", "peerDependencies")) {
      all.add(d);
      for (const deeper of needsOf(d)) all.add(deeper);
    }
    return all;
  };
  const after = new Map(ids.map((id) => [id, new Set(listed(id, "modify"))]));
  for (const id of ids) for (const d of needsOf(id)) after.get(d)?.add(id);
  const leads = new Set(["markdown"]);
  for (let size = 0; size !== leads.size; ) {
    size = leads.size;
    for (const id of ids) if ([...after.get(id)].some((next) => leads.has(next))) leads.add(id);
  }
  return Object.fromEntries([...leads].map((id) => [id, [...(after.get(id) ?? [])].filter((next) => leads.has(next))]));
}

// What the running request did in the installed plugin's Prism, which goes back with its reply, so
// each page's part in 11ty's order is known: `loaded` YAML, `asked` for YAML that was there, or
// `needs` it for Markdown's front matter in code of that language (`yaml`: whether it had it).
const highlighted = () => (S().highlighted ??= { loaded: false });

// Adds to what the request did, in order, what settles how often a code block in Markdown has its
// class: each time Prism loads Markdown it adds its hooks again, and the class is written once more.
// `id` is a language loaded; `how`: `once` (it is there from then on), `always` (it is loaded even
// if it was there), or `maybe`. Without one, the step is such a code block.
function prismStep(id, how) {
  const steps = (highlighted().steps ??= []);
  const last = steps.at(-1);
  if (id === undefined ? last === "block" : last?.[0] === id && last[1] === how) return;
  if (how === "once" && steps.some((step) => step[0] === id && step[1] === "once")) return;
  steps.push(id === undefined ? "block" : [id, how]);
}

// The place in the site's code, or in a package's, that called the worker: `file:line:column`.
function callingPlace(below) {
  const frames = (from) => {
    const trace = {};
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 24;
    Error.captureStackTrace(trace, from);
    const stack = String(trace.stack);
    Error.stackTraceLimit = limit;
    return stack.split("\n").map((line) => /^\s*at (?:.*? \()?(.+:\d+:\d+)\)?$/.exec(line)?.[1]).filter(Boolean);
  };
  const fileOf = (place) => place.replace(/:\d+:\d+$/, "");
  const own = fileOf(frames()[0] ?? "");
  return frames(below).find((place) => !place.startsWith("node:") && fileOf(place) !== own) ?? "";
}

// Follows YAML in the Prism that the installed plugin uses, from when the config has loaded. No load
// is missed, whoever makes it: Prism's loader and its grammars put a language in `Prism.languages`.
//
// `fixed`: YAML was there by then, so it is for every page, and what Prism writes is right in any
// order. Else a request that puts it there has `loaded` it. One that finds it there may be the first
// to load it in 11ty's order: it has if the same place in the code loaded it when it was missing
// (`if (!Prism.languages.yaml) load("yaml")`), and else it has `asked`, which Brrrty can't settle.
function watchYaml(pkg) {
  let Prism;
  let folder;
  try {
    Prism = pkg.prismRequire("prismjs");
    folder = path.dirname(pkg.prismRequire.resolve("prismjs/package.json")) + path.sep;
  } catch {
    return undefined;
  }
  const { languages } = Prism;
  const components = prismComponents(pkg);
  const reloads = markdownReloads(components);
  const answers = new Map();
  // What the plugin loads for the language `name`, of what matters here.
  const loadsFor = (name) => {
    if (!answers.has(name)) {
      const all = components.loads(components.named(name));
      answers.set(name, { yaml: all.has("yaml"), ids: [...all].filter((id) => Object.hasOwn(reloads, id)) });
    }
    return answers.get(name);
  };
  const loadsYaml = (name) => loadsFor(name).yaml;
  const followed = (key) => {
    const id = typeof key === "string" ? components.idOf(key) : undefined;
    return id !== undefined && Object.hasOwn(reloads, id) ? id : undefined;
  };
  const leadsTo = (from, to, seen = new Set([from])) =>
    reloads[from].some((next) => next === to || (!seen.has(next) && leadsTo(next, to, seen.add(next))));
  // How often Markdown's hooks are there.
  const hooks = () => (Prism.hooks?.all?.["after-tokenize"] ?? []).filter((hook) => String(hook).includes("code-block")).length;
  const isYaml = (key) => typeof key === "string" && loadsYaml(key);
  const frontMatter = () => languages.markdown?.["front-matter-block"]?.inside?.["front-matter"];
  const watch = {
    fixed: languages.yaml !== undefined,
    // `highlighting`: the plugin's highlighter runs, which says what it loads by the language.
    highlighting: false,
    // `starting`: the plugin itself runs, which 11ty does as it loads the config.
    starting: false,
    loadsYaml,
    // What there was before any page, and how often a code block then has its class.
    reloads: {
      after: reloads,
      first: Object.keys(reloads).filter((id) => languages[id] !== undefined),
      times: Math.max(1, hooks() + (languages.markdown === undefined ? 1 : 0)),
    },
    hooks,
    loadsFor,
    has: (id) => Object.hasOwn(languages, id),
    frontMatter,
    yaml: () => quietly(() => languages.yaml),
    // Whether front matter gets that YAML: not if Markdown was loaded first, without the loader.
    everywhere: () => watch.fixed && (languages.markdown === undefined || frontMatter()?.inside !== undefined),
  };
  let quiet = false;
  const quietly = (read) => {
    const was = quiet;
    quiet = true;
    try {
      return read();
    } finally {
      quiet = was;
    }
  };
  // Other code than the plugin looks a language up, and may load it if it isn't there.
  const lookedUp = (id, below) => {
    if (quiet || watch.highlighting || watch.starting || watch.reloads.first.includes(id)) return;
    if (S().highlighted?.steps?.some((step) => step[0] === id)) return;
    if (callingPlace(below).replace(/^file:\/\//, "").startsWith(folder)) return;
    prismStep(id, "maybe");
  };
  // A language is put there, by other code than the plugin if `highlighting` isn't set.
  let outside = { did: undefined, id: undefined };
  const loaded = (id) => {
    if (watch.highlighting) return;
    if (watch.starting) {
      if (!watch.reloads.first.includes(id)) watch.reloads.first.push(id);
      return;
    }
    const did = highlighted();
    // Prism's loader loads it again after the one before.
    if (outside.did === did && outside.id !== id && leadsTo(outside.id, id)) return prismStep(id, "maybe");
    if (outside.did === did && outside.id === id && did.steps.at(-1)[0] === id) return;
    outside = { did, id };
    prismStep(id, did.steps?.some((step) => step[0] === id && step[1] === "maybe") ? "once" : "always");
  };
  const loaders = new Set();
  const missed = new WeakMap();
  const asked = (below) => {
    if (quiet || watch.fixed || watch.highlighting || watch.starting) return;
    const place = callingPlace(below);
    if (place.replace(/^file:\/\//, "").startsWith(folder)) return;
    const did = highlighted();
    if (!Object.hasOwn(languages, "yaml")) {
      if (!missed.has(did)) missed.set(did, new Set());
      missed.get(did).add(place);
    } else if (loaders.has(place)) did.loaded = true;
    else if (!did.loaded) did.asked = true;
  };
  const put = (key, value) => {
    // On the object itself, for code that holds it from before.
    const get = () => {
      asked(get);
      return value;
    };
    Object.defineProperty(languages, key, { configurable: true, enumerable: true, get, set: (v) => put(key, v) });
    if (watch.starting) watch.fixed = true;
    if (watch.fixed) return;
    const did = highlighted();
    did.loaded = true;
    for (const place of missed.get(did) ?? []) loaders.add(place);
  };
  const traps = {
    get(target, key) {
      if (isYaml(key)) asked(traps.get);
      const id = followed(key);
      if (id !== undefined) lookedUp(id, traps.get);
      return quietly(() => target[key]);
    },
    has(target, key) {
      if (isYaml(key)) asked(traps.has);
      const id = followed(key);
      if (id !== undefined) lookedUp(id, traps.has);
      return key in target;
    },
    getOwnPropertyDescriptor(target, key) {
      if (isYaml(key)) asked(traps.getOwnPropertyDescriptor);
      const id = followed(key);
      if (id !== undefined) lookedUp(id, traps.getOwnPropertyDescriptor);
      const d = Reflect.getOwnPropertyDescriptor(target, key);
      return d?.get ? { value: quietly(d.get), writable: true, enumerable: true, configurable: true } : d;
    },
    ownKeys(target) {
      asked(traps.ownKeys);
      return Reflect.ownKeys(target);
    },
    set(target, key, value) {
      if (isYaml(key) && !watch.fixed) put(key, value);
      else target[key] = value;
      const id = followed(key);
      if (id !== undefined) loaded(id);
      return true;
    },
    defineProperty(target, key, d) {
      const id = followed(key);
      if (!isYaml(key) || watch.fixed || !("value" in d)) {
        const done = Reflect.defineProperty(target, key, d);
        if (done && id !== undefined) loaded(id);
        return done;
      }
      put(key, d.value);
      if (id !== undefined) loaded(id);
      return true;
    },
  };
  Prism.languages = new Proxy(languages, traps);
  return watch;
}

// The installed plugin's highlighter, `found`, with Markdown's front matter as 11ty's order of the
// pages gives it. Prism highlights it as YAML when YAML was loaded before, which here follows the
// order Node is asked in. In a page's Markdown the answer is known fence by fence (`rendering.yaml`,
// then what the page's own fences load), and only that fence is given it: Prism stays as it was.
//
// `watching()`: see `watchYaml`; nothing while the config loads.
function followFrontMatter(found, { prismRequire }, rendering, watching) {
  let ownYaml;
  // YAML's grammar without loading it, which would change what other code gets.
  const yamlGrammar = () => {
    if (ownYaml === undefined) {
      const apart = { languages: {} };
      new Function("Prism", fs.readFileSync(prismRequire.resolve("prismjs/components/prism-yaml.js"), "utf8"))(apart);
      ownYaml = apart.languages.yaml;
    }
    return ownYaml;
  };
  return (code, language, ...rest) => {
    const watch = watching();
    if (watch === undefined) return found(code, language, ...rest);
    const highlight = () => {
      watch.highlighting = true;
      try {
        return found(code, language, ...rest);
      } finally {
        watch.highlighting = false;
      }
    };
    const name = String(language ?? "").split("/")[0];
    const html = highlight();
    const { yaml: loadsYaml, ids } = watch.loadsFor(name);
    for (const id of ids) {
      // The plugin loads one that Prism has no grammar named for (`js-extras`) at each block.
      if (!watch.has(id)) prismStep(id, "always");
      else if (!watch.reloads.first.includes(id)) prismStep(id, "once");
    }
    // A code block in a language, in Markdown: Brrrty settles how often its class is written.
    if (typeof html === "string" && html.includes('<span class="token code-block language-')) {
      prismStep();
      const did = highlighted();
      did.reloads = watch.reloads;
      if (watch.hooks() > watch.reloads.times) did.more = true;
    }
    if (watch.fixed) return html;
    const did = highlighted();
    if (loadsYaml) did.loaded = true;
    // Prism escapes `<` in the code, so this is its own.
    if (typeof html !== "string" || !html.includes('<span class="token front-matter')) return html;
    const token = watch.frontMatter();
    if (!token) return html;
    const had = token.inside;
    if (!did.loaded && did.needs === undefined) {
      did.needs = name;
      did.yaml = had !== undefined;
    }
    if (!rendering.running) return html;
    const yaml = did.loaded || rendering.yaml;
    if (yaml === (had !== undefined)) return html;
    token.inside = yaml ? (watch.yaml() ?? yamlGrammar()) : undefined;
    try {
      return highlight();
    } finally {
      token.inside = had;
    }
  };
}

// 11ty's `Markdown` engine for the config's markdown library: the instance `setLibrary("md", lib)`
// gave, else `markdownIt({ html: true })` (the `markdown-it` that `@11ty/eleventy` resolves),
// then `disable("code")` when it has one (not before 11ty 2.0), then each `amendLibrary("md", fn)` in the order
// added, once. A page renders as `lib.render(source, env)`; `env` holds the page's data (see below).
//
// The site's filters may share the library, and what they give follows whether it is set up. 11ty
// does that as it reads the first `.md` template, before any page renders, so Brrrty asks for it
// then (`markdownSetup`). Without a `.md` template (a page that only names `md` in its
// `templateEngineOverride`) the first render does it, in 11ty too.
function markdownRunner(library, amendments, findHighlighter, rendering, watching) {
  let lib;
  let failed = null;
  const make = () => {
    if (library === undefined) {
      let markdownIt;
      try {
        const eleventyDir = path.dirname(requireHere.resolve("@11ty/eleventy"));
        markdownIt = createRequire(path.join(eleventyDir, "brrrty-resolve.js"))("markdown-it");
      } catch {
        markdownIt = requireHere("markdown-it");
      }
      library = (markdownIt && markdownIt.default ? markdownIt.default : markdownIt)({ html: true });
    }
    // 11ty's `setLibrary`: the plugin's `addMarkdownHighlighter` function is set as the
    // library's `highlight` option first, then `disable("code")`, then the amendments.
    const highlight = findHighlighter?.();
    if (highlight && typeof library.set === "function") library.set({ highlight });
    if (!process.env.BRRRTY_MARKDOWN_INDENTED_CODE && typeof library.disable === "function") {
      library.disable("code");
    }
    for (const amend of amendments) amend(library);
    return library;
  };
  // Set up once: what the config's code throws there is what every render gets.
  const ready = () => {
    if (failed !== null) throw failed.error;
    try {
      return (lib ??= make());
    } catch (error) {
      failed = { error };
      throw error;
    }
  };
  const run = (source, dataKeys, values, yaml) => {
    ready();
    // 11ty gives the library the page's whole data. Brrrty passes every plain top-level key
    // (`values`) except `collections`, in one render. A read of a key the page's data has
    // (`dataKeys`) that wasn't passed (a function, a collection) would be undefined here (a silent
    // mismatch), so the page is refused instead, also when the library throws on that undefined.
    // A write to a key the data has would change what the layout sees in 11ty, which Brrrty
    // doesn't carry, so that refuses too. A key the data doesn't have is undefined in 11ty too (a
    // plugin's own state like `env.markdownItAnchor`), so it reads and writes the same.
    const have = new Set(dataKeys);
    const unread = new Set();
    const written = new Set();
    const base = copyHeld(values);
    const miss = (target, key) => {
      if (typeof key === "string" && !(key in target) && have.has(key)) unread.add(key);
    };
    const wrote = (key) => {
      if (typeof key === "string" && have.has(key)) written.add(key);
    };
    const env = new Proxy(base, {
      get: (target, key, receiver) => {
        miss(target, key);
        return Reflect.get(target, key, receiver);
      },
      has: (target, key) => {
        miss(target, key);
        return key in target;
      },
      getOwnPropertyDescriptor: (target, key) => openDescriptor(target, key),
      set: (target, key, value, receiver) => {
        wrote(key);
        return Reflect.set(target, key, value, receiver);
      },
      defineProperty: (target, key, desc) => {
        wrote(key);
        return Reflect.defineProperty(target, key, desc);
      },
      deleteProperty: (target, key) => {
        wrote(key);
        return Reflect.deleteProperty(target, key);
      },
      // Enumerating (`Object.keys`, `for...in`, spread, `JSON.stringify`) would list the keys that
      // weren't passed in 11ty, so it counts as a read of each of them.
      ownKeys: (target) => {
        for (const key of have) if (!(key in target)) unread.add(key);
        return Reflect.ownKeys(target);
      },
    });
    const names = (set) => [...set].map((k) => `env.${k}`).join(", ");
    let html;
    try {
      rendering.source = source;
      rendering.running = true;
      rendering.yaml = yaml === true;
      html = lib.render(source, env);
    } catch (e) {
      if (unread.size === 0) throw e;
    } finally {
      rendering.running = false;
    }
    if (unread.size > 0) {
      throw new Error(`the markdown-it library from your 11ty config reads ${names(unread)}, which Brrrty can't pass (it isn't plain data, or it is \`collections\`)`);
    }
    if (written.size > 0) {
      throw new Error(`the markdown-it library from your 11ty config writes ${names(written)}, which 11ty passes on to the layout and Brrrty doesn't`);
    }
    return html;
  };
  run.library = () => {
    const library = ready();
    // Before any page renders: the config's YAML is there for what Brrrty highlights too.
    if (watching()?.everywhere()) highlighted().loaded = true;
    return library;
  };
  // See `argumentUnopened`.
  run.brrrtyOpensHeld = true;
  return run;
}

// The filters 11ty's Nunjucks engine adds as asynchronous, which it does after all the others.
const nunjucksAsync = new WeakSet();

// Which of `functions` (the config's, with those of the plugins Brrrty runs in their place) each
// name is, in every engine, by 11ty's rules: the last one added, but in Nunjucks the last
// asynchronous one if there is any. On a JavaScript template's `this`, shortcodes count too.
// Everything that looks a filter up goes by this answer: Brrrty's engines, `this` and the feeds
// through `lost` and `replacedFilters`, the site's own Nunjucks and LiquidJS here.
function filterWinners(functions) {
  const won = { nunjucks: new Map(), liquid: new Map(), javascript: new Map() };
  for (const f of functions) {
    for (const engine of enginesOf(f)) {
      const was = won[engine].get(f.name);
      if (engine === "nunjucks" && was && nunjucksAsync.has(was) && !nunjucksAsync.has(f)) continue;
      won[engine].set(f.name, f);
    }
  }
  return won;
}
// The engines whose filters `f` is one of.
function enginesOf(f) {
  const filter = f.kind === "filter" || f.kind === "nativeFilter";
  if (!filter && f.kind !== "shortcode" && f.kind !== "pairedShortcode") return [];
  return ["nunjucks", "liquid", "javascript"].filter((engine) => (f.engine === "all" || f.engine === engine) && (filter || engine === "javascript"));
}
// Puts on each function the engines where another one of its name won.
function markLosers(functions, won) {
  for (const f of functions) {
    const lost = enginesOf(f).filter((engine) => won[engine].get(f.name) !== f);
    if (lost.length > 0) f.lost = lost;
  }
}
const lostIn = (f, engine) => f.lost !== undefined && f.lost.includes(engine);

// 11ty 3's own asynchronous filter. Its others come first and aren't, so any of the config's wins.
const RENDER_TRANSFORMS = { kind: "nativeFilter", name: "renderTransforms", engine: "all" };
nunjucksAsync.add(RENDER_TRANSFORMS);

// What 11ty's HTML `<base>` plugin and the RSS plugin add (`plugins/rss` in brrrty-core).
const HTML_BASE_FILTERS = [{ name: "addPathPrefixToFullUrl" }, { name: "htmlBaseUrl" }, { name: "transformWithHtmlBase", async: true }];
const RSS_FILTERS = [
  ...["getNewestCollectionItemDate", "dateToRfc3339", "dateToRfc822", "absoluteUrl", "rssLastUpdatedDate", "rssDate"].map((name) => ({ name, engine: "nunjucks" })),
  { name: "htmlToAbsoluteUrls", engine: "nunjucks", async: true },
];
// The RSS plugin's from 3.1. Before that `feedPlugin` adds `eleventyFeedHead` alone.
const RSS_FEED_FILTERS = [{ name: "eleventyFeedHasUrl" }, { name: "eleventyFeedSortByDate" }, { name: "eleventyFeedHead" }];
const rssFeedFilters = (version) => !/^(?:2|3\.0)\./.test(version);

// 11ty's Nunjucks engine for a config that gave its own environment (`setLibrary("njk", env)`):
// 11ty adds its filters and globals to that environment, then renders each template as
// `new Template(source, env, inputPath).render(data)`, so `{% include %}` and `{% extends %}`
// resolve through the environment's own loader. Shortcodes and async filters would need the
// same wiring: they are refused rather than left out.
//
// 11ty's own `url`, `slug` and `slugify` and the collection item filters run in Node too (JavaScript
// twins that never cross the bridge). The filters Brrrty has only natively (a filter from
// brrrty.config.rhai, the RSS plugin's) are not in Node. A filter the environment
// lacks is answered by the same table a JavaScript template's `this` has (`filterFunctions`), without
// the config's functions: the call goes to Brrrty and back during the one render, so each template
// renders once and the site's own filters and globals run once per call, as in 11ty, and no filter
// Brrrty knows is left out.
//
// A config filter or a global function gets 11ty's `this` (`augmentFunction`): `ctx`, `page` and
// `eleventy` of the template being rendered.
//
// A render that throws in the site's own code (a filter, a global, the loader, a template error)
// gives `{ brrrtyThrew }`: 11ty stops the build there too. A refusal of Brrrty's own is thrown,
// and Brrrty says it is its own gap.
function njkRunner(env, functions, values) {
  let ready = false;
  let host = null;
  const isSafe = (a) => a instanceof String && a.constructor && a.constructor.name === "SafeString";
  // A site's own filter reads the site's data through the layer that watches what it reads and
  // writes, which is slow on a filter that goes over a whole big collection on every page (a
  // navigation plugin's breadcrumbs: an hour on a thousand pages, where 11ty takes seconds). A
  // single call that reads more than this many properties is refused, naming the filter and the
  // count, rather than the build running on for an hour.
  const readsMax = Number(process.env.BRRRTY_JS_FILTER_READS_MAX) || 200000;
  // A filter's `this` has the keys of 11ty's (`nunjucksContext`); `augmentObject` leaves out a
  // `page` or `eleventy` the variables lack.
  const filterThis = (ctx) => nunjucksContext(true, ctx, Object.fromEntries(["page", "eleventy"].filter((k) => ctx[k]).map((k) => [k, ctx[k]])));
  const globalThisArg = (ctx) => ({ ctx, page: ctx.page, eleventy: ctx.eleventy });
  const augment = (fn, name, thisOf) =>
    function (...args) {
      const ctx = this && this.ctx;
      const [was, wasMax, wasOver] = [readMeter.n, readMeter.max, readMeter.over];
      readMeter.n = 0;
      readMeter.max = readsMax;
      readMeter.over = () =>
        refuse(
          `calls the filter \`${name}\`, which reads more than ${readsMax.toLocaleString("en-US")} properties of the site's data in one call; 11ty does that in milliseconds, but Brrrty runs a site's own filters through a layer that watches what they read, which costs about a microsecond a read (so at least ${(readsMax / 1e6).toFixed(1)} s a call and every page that calls it pays that), so a filter like that on every page of a big site makes the build far slower than 11ty. Brrrty refuses the pages that call it`,
        );
      try {
        return fn.apply(ctx ? thisOf(ctx) : {}, args);
      } finally {
        [readMeter.n, readMeter.max, readMeter.over] = [was + readMeter.n, wasMax, wasOver];
      }
    };
  const hostFilter = (name) => {
    // Brrrty's own: a function of the config's for Nunjucks is in the environment.
    if (host === null) host = filterFunctions(AS_CALLED, true);
    const f = host[name];
    if (typeof f !== "function") {
      throw refuse(`needs the filter \`${name}\`, which is not in the site's Nunjucks environment, and Brrrty has no filter of that name to add (11ty adds its own and its plugins' filters to that environment)`);
    }
    // 11ty's own `url`, `slug` and `slugify` run here (twins.mjs) and see a `SafeString` as 11ty's do.
    if (twins.get(name) === f) return f;
    return function (...args) {
      const ctx = this && this.ctx;
      return f.apply({ ctx, page: ctx && ctx.page, eleventy: ctx && ctx.eleventy }, args.map((a) => (isSafe(a) ? String(a) : a)));
    };
  };
  const prepare = () => {
    ready = true;
    for (const f of functions) {
      const forNunjucks = f.engine === "all" || f.engine === "nunjucks";
      if (!forNunjucks) continue;
      if (f.kind === "shortcode" || f.kind === "pairedShortcode") {
        throw new Error(`the ${f.kind === "shortcode" ? "shortcode" : "paired shortcode"} \`${f.name}\` can't be added to the Nunjucks environment from setLibrary("njk", ...) yet`);
      }
      if (f.kind !== "filter" || lostIn(f, "nunjucks")) continue;
      if (f.async) throw new Error(`the async filter \`${f.name}\` can't be added to the Nunjucks environment from setLibrary("njk", ...) yet`);
      env.addFilter(f.name, augment(f.fn, f.name, filterThis));
    }
    for (const { name, value } of values.nunjucksGlobals || []) env.addGlobal(name, typeof value === "function" ? augment(value, name, globalThisArg) : value);
    const getFilter = env.getFilter.bind(env);
    env.getFilter = (name) => (env.filters[name] ? getFilter(name) : hostFilter(name));
  };
  // 11ty keeps a layout's compiled template and renders it for every page, and nunjucks'
  // `renderString` compiles its source again on each call, which on a site of a thousand pages
  // is minutes. So a `Template` is made here (what `renderString` makes) and kept by source.
  // Only the last few are kept: a page's own source is rendered once.
  let templateClass;
  const kept = new Map();
  const compiled = (source, file) => {
    if (templateClass === undefined) {
      try {
        const nj = requireHere("nunjucks");
        templateClass = typeof nj.Template === "function" && typeof nj.Environment === "function" && env instanceof nj.Environment ? nj.Template : null;
      } catch {
        templateClass = null;
      }
    }
    if (templateClass === null) return { render: (ctx) => env.renderString(source, ctx, file ? { path: file } : {}) };
    const key = (file || "") + "\0" + source;
    let t = kept.get(key);
    if (t === undefined) {
      if (kept.size >= 64) kept.delete(kept.keys().next().value);
      t = new templateClass(source, env, file || undefined);
      kept.set(key, t);
    }
    return t;
  };
  return (source, data, name, file) => {
    if (!ready) prepare();
    // A key Brrrty can't give yet (`collections` while a permalink renders) stays out of the
    // context nunjucks copies, and is a global that refuses when the template reads it.
    const ctx = {};
    const withheld = [];
    for (const key of Object.keys(data)) {
      const d = Object.getOwnPropertyDescriptor(data, key);
      if (d && d.get && trapGetters.has(d.get)) withheld.push([key, d]);
      else ctx[key] = data[key];
    }
    const saved = withheld.map(([key]) => [key, Object.getOwnPropertyDescriptor(env.globals, key)]);
    for (const [key, d] of withheld) Object.defineProperty(env.globals, key, { get: d.get, enumerable: true, configurable: true });
    let html;
    try {
      html = compiled(source, file).render(ctx);
    } catch (e) {
      if (e && e.brrrtyRefusal) throw e;
      return { brrrtyThrew: String((e && e.message) || e) };
    } finally {
      for (const [key, d] of saved) {
        if (d) Object.defineProperty(env.globals, key, d);
        else delete env.globals[key];
      }
    }
    return html;
  };
}

// 11ty's `Template.runPreprocessors` for the preprocessors that match this page (`entries`, in
// 11ty's order): each is called with `this = { inputPath }` and `(data, content)`. An explicit
// `false` skips the page (the others still run), a truthy return replaces the content.
// Returns what the page now is, with the `data` the preprocessors changed.
// On a JavaScript template (`template` is its id) `content` is its instance object, as in 11ty's
// `TemplateContent.getInputContent`; a returned string replaces the page's output (`replaced`),
// any other truthy value is named in `other` for Brrrty to refuse.
async function runPreprocessors(entries, given, content, inputPath, template) {
  const instance = typeof template === "number" ? templates[template]?.inst : undefined;
  if (instance !== undefined) content = instance;
  // The page's own copy of the top-level keys, so a preprocessor can set `data.title`; a write
  // inside a value shared with other pages is still caught (11ty would keep it for them).
  // Copying reads each value, which a part that can't cross may refuse: such a key refuses in the
  // copy too.
  const data = {};
  for (const key of Object.keys(given)) {
    const get = Object.getOwnPropertyDescriptor(given, key)?.get;
    if (get !== undefined && withheldParts.has(get)) trapKey(data, key, trapWhys.get(get), false, false, withheldParts.get(get).$x);
    else Object.defineProperty(data, key, { value: given[key], writable: true, enumerable: true, configurable: true });
  }
  let skipped = false;
  for (const { name, fn } of entries) {
    let ret;
    try {
      ret = await fn.call({ inputPath }, data, content);
    } catch (e) {
      throw new Error(`Preprocessor \`${name}\` encountered an error when transforming ${inputPath}: ${e?.message ?? e}`);
    }
    if (ret === false) skipped = true;
    else if (ret) content = ret;
  }
  if (instance !== undefined) {
    if (content === instance) return { skipped, content: "", data };
    if (typeof content === "string") return { skipped, content, replaced: true, data };
    const other = Buffer.isBuffer(content) ? "a Buffer" : typeof content === "function" ? "a function" : typeof content === "object" ? "an object" : `a ${typeof content}`;
    return { skipped, content: "", other, data };
  }
  return { skipped, content, data };
}

// The `addExtension` entries by extension, as 11ty's `extensionMap` has them: keyed as written,
// while file names are looked up in lowercase, so no file has a key with an uppercase letter
// (`getExtensionsFromKey` and `removeTemplateExtension` still see it). The worker
// compiles a custom template's file with its entry's `compile` (see `customInstance`).
const customExtensions = new Map();
// The entry for an extension Brrrty names: as written, else in lowercase.
const customEntry = (ext) => customExtensions.get(String(ext)) ?? customExtensions.get(String(ext).toLowerCase());
// The `addDataExtension` entries by extension (lowercase, no dot): `{ parser, read, encoding }`.
// The worker parses a global data file of the extension with its entry (see `getDataValue`).
const dataExtensions = new Map();
// The config's `setFrontMatterParsingOptions({ engines: { yaml } })` parse function, if any.
let frontMatterYaml = null;
// The options gray-matter would build around it (`defaults(options)`), minus `filePath`.
let frontMatterOptions = {};
let customConfig;
// Whether the config added the I18n plugin, which makes 11ty's collection item filters locale aware.
let i18nAdded = false;
// Reads `dir`, `pathPrefix` or `directories` of 11ty's own config (`resolved` in the recorder).
let resolvedConfig;
// The config's `addTemplate` calls: `{ inputPath, content, data }`.
const virtualTemplates = [];

// Finds a wrapper around `write` on the site's installed `@11ty/eleventy`, and whether 11ty calls it.
//
// 11ty's command line loads the config, awaits `init()` and calls `write()`. A wrapper installed by
// then runs. One installed from a `setImmediate` is there in time only if something 11ty awaits
// waits on I/O, so that the event loop turns. Brrrty's own loop turns at other places. So each
// piece of the site's code that 11ty runs before `write()` runs as a step here, and a wrapper
// counts as installed in time only when it appears during a step 11ty waits for.
//
// Measured on 11ty 1.0.0, 1.0.2, 2.0.1 and 3.1.8, 40 builds a case (`probes/write-wrapper-timing`
// in brrrty/corpus):
// - 3.x awaits the config function, the plugins and the `eleventy.config` handlers.
// - 2.x awaits only the handlers.
// - 1.x awaits the handlers and the global data, and reads JSON with `dataTemplateEngine`, and any
//   `addDataExtension` file, asynchronously. It also always checks the input folder that way: on
//   1.0.0 that alone lets a late wrapper in on about half the builds, on 1.0.2 on none.
function eleventyWriteWrapper() {
  const major = () => parseInt(siteEleventy()?.version, 10);
  // The wrapper there is now.
  const current = () => replacedMethod("Eleventy", "write");
  const turns = () => performance.nodeTiming.uvMetricsInfo?.loopCount;
  // The wrapper 11ty calls for certain, if any.
  let inTime;
  // Whether some step waited, so that a wrapper that came later may have been in time.
  let waited = false;
  const step = async (awaited, f, from) => {
    let before;
    let start;
    let atReturn;
    let pending = false;
    const call = () => {
      before = current();
      start = turns();
      const r = f();
      atReturn = current();
      pending = typeof r?.then === "function";
      return r;
    };
    const result = await (from ? from(call) : call());
    const after = awaited ? current() : atReturn;
    // How often the loop turned while the site's code ran: twice or more holds one whole turn, with
    // the `setImmediate` callbacks in it, wherever the first began. An older Node doesn't count
    // them, so any promise may have waited.
    const turned = !pending ? 0 : start === undefined ? 1 : turns() - start;
    // With a whole turn, a wrapper that Brrrty's own loop let in just before is in time for 11ty too.
    if (after !== before || (awaited && turned > 1)) inTime = after;
    // 1.x doesn't wait for a plugin, but one that reads files slows its own check of the input
    // folder, which may let the wrapper in.
    if (turned > 0 && (awaited || major() === 1)) waited = true;
    return result;
  };
  // The global data files 11ty 1.x reads before `write()`, by what decides whether it waits.
  const dataFiles = (dir, out = new Set()) => {
    let entries = [];
    try {
      entries = fs.readdirSync(dir);
    } catch {}
    for (const name of entries) {
      const file = path.join(dir, name);
      let folder = false;
      try {
        folder = fs.statSync(file).isDirectory();
      } catch {}
      if (folder) dataFiles(file, out);
      else out.add(path.extname(name).slice(1));
    }
    return out;
  };
  return {
    major,
    // The config file's import, which turns the loop by itself, before the config can defer anything.
    async loading(f) {
      const result = await f();
      inTime = current();
      return result;
    },
    // Code 11ty awaits in every version.
    awaited: (f) => step(true, f),
    unawaited: (f) => step(false, f),
    // The config function and the plugins, which 11ty awaits since 3.0.
    config: (f, from) => step(major() >= 3, f, from),
    // The functions given to `addGlobalData`, which only 1.x calls before `write()`.
    globalData: (f) => (major() === 1 ? step(true, f) : f()),
    // `{ write }`, or `{ refused }`: what to say when 11ty may or may not call it.
    async find(returned, dataDir) {
      const found = siteEleventy();
      if (!found) return;
      // Plugins wrap it in a `setImmediate`: let those queued while the config loaded run.
      await new Promise((resolve) => setImmediate(resolve));
      let last = current();
      if (!last && !loadHooks) {
        last = await replacedMethodEvenUnseen("Eleventy", "write");
        if (last) return { refused: "a plugin that wraps Eleventy's `write` from an ES module (Node 22.15 or later is needed to run it)" };
      }
      if (last === inTime) return inTime && { write: inTime };
      const { version } = found;
      const late = { refused: `a plugin that wraps Eleventy's \`write\` late, which 11ty ${version} may call or not` };
      if (major() === 1) {
        const files = dataFiles(dataDir);
        if ((returned?.dataTemplateEngine && files.has("json")) || [...dataExtensions.keys()].some((e) => files.has(e))) return { write: last };
        if (version !== "1.0.2" || waited || files.has("js") || files.has("cjs")) return late;
      } else if (![2, 3].includes(major()) || waited) return late;
      return inTime && { write: inTime };
    },
  };
}

function configRecorder() {
  const values = { passthroughCopy: [], ignores: [] };
  const functions = [];
  // Whether 11ty's config has been made (see `AFTER_MERGE`), the event whose handlers run, and
  // whether Brrrty has been sent what the config gave (`done`).
  let merged = false;
  let eventNow = null;
  let sent = false;
  // The kinds `done` sent (see `LOST_BEFORE`), which of the site's code runs now that may not add to
  // them, and the first call it made that would be lost, kept in case it catches the error.
  let sentKinds;
  let runsLate = null;
  let lostCall = null;
  // The path prefix and folders of 11ty's own config, which stay what they were at the merge:
  // `eleventyConfig` only gives back what a handler sets on it.
  let built;
  const resolved = (key) => (merged ? built[key] : target[key]);
  // What was added by name after the merge: no page gets it, but `getFilter` and its like read
  // `UserConfig`, so they do.
  const addedLate = [];
  const unsupported = [];
  // 11ty's `UserConfig` starts both with these; 1.x has its own `ignores` entry and nothing to watch.
  const old = eleventyMajor() < 2;
  const nodeModules = old ? "node_modules/**" : "**/node_modules/**";
  const defaultIgnores = old ? [nodeModules] : [nodeModules, ".git/**"];
  const ignores = new Set(defaultIgnores);
  const notedAt = (method) => unsupported.push({ method, at: configPlace() });
  const methods = {};
  // The calls the config and its plugins made, for 11ty's own `UserConfig` (see `realConfig`).
  const calls = callRecord();
  // 11ty's `eleventyConfig.benchmarkManager`: plugins ask it for a timer around their work.
  const benchmark = { before() {}, after() {}, get: () => benchmark };
  // 11ty's `eleventyConfig.htmlTransformer` (plugins call `addUrlTransform` and
  // `addPosthtmlPlugin`): not run by Brrrty's JS config, so each call is recorded as
  // unsupported instead of throwing a TypeError at config load.
  // Plugins also test `"addPosthtmlPlugin" in eleventyConfig.htmlTransformer` (eleventy-img's
  // transform plugin does), so `in` answers true for 11ty 3.1.8's `HtmlTransformer` methods.
  const HTML_TRANSFORMER_METHODS = new Set([
    "setUserConfig", "addPosthtmlPlugin", "remove", "addUrlTransform", "setPosthtmlProcessOptions",
    "isTransformable", "getCallbacks", "getPlugins", "transformContent",
  ]);
  // `addPosthtmlPlugin(extensions, fn, options)` is kept as a function: Brrrty runs it in Node,
  // on the pages whose output extension it names, with `posthtml` (see `runPosthtml`).
  // `seq` orders it among the native plugins Brrrty runs itself (`values.nativeOrder`).
  let seq = 0;
  let posthtmlPlugins = 0;
  const addPosthtmlPlugin = (extensions, fn, options = {}) => {
    if (typeof fn !== "function") return notedAt("htmlTransformer.addPosthtmlPlugin");
    // `enabled` is called by 11ty for every page: not modelled.
    if (options && options.enabled !== undefined) return notedAt("htmlTransformer.addPosthtmlPlugin (with `enabled`)");
    const priority = options && typeof options.priority === "number" ? options.priority : 0;
    posthtmlPlugins++;
    functions.push({
      kind: "posthtml",
      name: options && options.name !== undefined ? String(options.name) : "",
      extensions: String(extensions || ""),
      priority,
      seq: seq++,
      options: options ? options.pluginOptions : undefined,
      fn,
    });
  };
  const htmlTransformer = new Proxy({}, {
    has(_t, key) {
      return typeof key === "string" && HTML_TRANSFORMER_METHODS.has(key);
    },
    get(_t, key) {
      if (typeof key === "symbol" || key === "then") return;
      if (key === "addPosthtmlPlugin") return addPosthtmlPlugin;
      return () => {
        notedAt(`htmlTransformer.${key}`);
      };
    },
  });
  // 11ty 3.1.8 `UserConfig.namespace`: while the callback runs, the names that 11ty's
  // `getNamespacedName` covers (filters, shortcodes, transforms, preprocessors, collections,
  // global data and Nunjucks globals) are registered as `prefix + name`. Every recorder method
  // that takes such a name reads it through `namespaced`; none may register a bare name.
  // 11ty's `namespace` is async: it sets the prefix (a non-empty string only; set, not nested),
  // awaits the callback and then clears it, so a call that is not awaited keeps the prefix for
  // the sync code after it. It does not clear on a throw. `addPlugin` keeps the prefix it was
  // queued under and `runPlugins` restores it (11ty's `processPlugins`).
  let activeNamespace = "";
  const namespaced = (name) => activeNamespace + String(name);
  methods.namespace = async (prefix, fn) => {
    const valid = prefix && typeof prefix === "string";
    if (valid) activeNamespace = prefix;
    await fn(proxy);
    if (valid) activeNamespace = "";
  };
  for (const [method, [kind, engine, asyncFlag]] of Object.entries(CONFIG_FUNCTIONS)) {
    methods[method] = (name, fn, flag) => {
      if (typeof fn !== "function") {
        throw new Error(`Unable to add ${kind} "${name}": the callback must be a function (\`${method}\`)`);
      }
      const isAsync = asyncFlag !== null ? asyncFlag : flag === true || util.types.isAsyncFunction(fn);
      // Brrrty's own opt-in, a promise the order check can't verify: a filter registered with
      // `{ brrrtyPure: true }` (as the third argument) gives the same result for the same arguments,
      // so the check doesn't replay it and Brrrty remembers its results. 11ty ignores a third
      // argument it doesn't use.
      const pure = kind === "filter" && flag !== null && typeof flag === "object" && flag.brrrtyPure === true;
      const called = kind === "transform" ? bufferTransform(fn) : method === "addNunjucksAsyncFilter" || (method === "addNunjucksFilter" && flag === true) ? withCallback(fn) : fn;
      if (pure) declaredPure.add(called);
      // Nunjucks hands such a filter a callback, which it may call before it returns.
      const callback = kind === "filter" && called !== fn ? { callback: true } : {};
      // 11ty keeps transforms in an object, and its `delayed` bundle swap is a plugin queued
      // before any of the config's, so a transform first added from the queue on runs after it.
      const late = kind === "transform" && pluginsStarted ? { afterDelayedBundles: true } : {};
      const added = { kind, name: namespaced(name), engine, async: isAsync, ...callback, ...(pure ? { brrrtyPure: true } : {}), ...late, fn: called };
      // Where 11ty puts it: only `addFilter` looks at the function, only `addNunjucksFilter` at the flag.
      if (asyncFlag || (engine === "all" ? util.types.isAsyncFunction(fn) : engine === "nunjucks" && flag)) nunjucksAsync.add(added);
      (merged ? addedLate : functions).push(added);
    };
  }
  // 11ty 3.1.8 `UserConfig.addPlugin`: a plugin (a function, or `{ configFunction }`) is
  // called with the config and its options after the config function returns, in the
  // order added, unless `options.immediate` runs it now.
  const queue = [];
  // 11ty's `processPlugins` turns plugin execution on: an `addPlugin` made while a plugin runs
  // (nested) runs the inner plugin at once, so what it adds comes before what the outer plugin
  // adds after the call. Outside, the plugin waits in the queue.
  let executing = false;
  // Set for good once the queue starts (`eleventy.config` handlers run after it).
  let pluginsStarted = false;
  const enqueue = (item) => {
    if (!executing) {
      queue.push(item);
      return;
    }
    const saved = activeNamespace;
    activeNamespace = item.namespace;
    try {
      return executePlugin(item, false);
    } finally {
      activeNamespace = saved;
    }
  };
  // The folders in the output that plugins make in an `eleventy.before` handler. Doctor runs no
  // handlers (they may write into the site), so it makes these, in its own scratch folder.
  const doctorFolders = [];
  const runPlugin = (fn, options) => {
    if (process.env.BRRRTY_DOCTOR_SCRATCH && makesImageFolder(fn)) doctorFolders.push(options?.outputDir || "og-images");
    return runPluginCode(fn, options);
  };
  const makeDoctorFolders = () => {
    for (const folder of doctorFolders) {
      const made = path.join(directories.output, String(folder));
      if (`${made}${path.sep}`.startsWith(path.join(directories.output))) fs.mkdirSync(made, { recursive: true });
    }
  };
  // eleventy-plugin-webc loads `@11ty/webc` in an `eleventy.before` handler of its own, and its
  // templates don't compile without it. The handler writes nothing, so a survey or dry run,
  // which runs no other handler, runs it too (`beforeSurvey`).
  let configFolder;
  let surveySafe = false;
  const onlyLoads = (fn) => {
    try {
      const entry = createRequire(path.join(configFolder, "brrrty-resolve.js")).resolve("@11ty/eleventy-plugin-webc");
      return requireHere.cache[entry]?.exports === fn;
    } catch {
      return false;
    }
  };
  // The options of the serverless plugin while it runs, else null.
  let serverless = null;
  const runPluginCode = (fn, options) => {
    const was = surveySafe;
    const wasServerless = serverless;
    surveySafe = onlyLoads(fn);
    serverless = eleventyPackageExports().serverless.has(fn) ? { ...options } : null;
    try {
      // Its `on` calls are all made before it returns.
      const result = runImagePlugin(fn, () => fn(proxy, options), functions, { config: proxy, logger, loggerWas, directories });
      if (serverless && process.env.ELEVENTY_SOURCE === "cli" && !REPLAY_ROLE) {
        // The default is to write them; `redirects` set to nothing writes none. A function of the site's
        // own takes the plugin's URL map, which Brrrty doesn't make.
        const own = serverless.copyEnabled !== false && typeof serverless.redirects === "function";
        const toml = serverless.copyEnabled !== false && !own && (!("redirects" in serverless) || serverless.redirects);
        const redirects = own ? " and doesn't run your `redirects` function, so what that writes is missing" : toml ? " or its redirects in `netlify.toml`" : "";
        process.stderr.write(`warning: 11ty's serverless plugin (\`${serverless.name}\`): Brrrty builds the pages but doesn't write all of the function bundle${redirects}. Build with 11ty to deploy the function.\n`);
      }
      linkerRan(fn, options, values.globalData);
      return result;
    } finally {
      surveySafe = was;
      serverless = wasServerless;
    }
  };
  methods.addPlugin = (plugin, options = {}) => {
    const fn = typeof plugin === "function" ? plugin : plugin && plugin.configFunction;
    if (typeof fn !== "function") return notedAt("addPlugin");
    if (plugin.eleventyPluginOptions?.unique && inQueue((q) => pluginName(q.plugin) === pluginName(plugin))) return;
    // 11ty's own IdAttributePlugin, HtmlBasePlugin, InputPathToUrlTransformPlugin and RenderPlugin, with no options: Brrrty runs them
    // natively, so their `htmlTransformer` calls are not recorded (they would refuse every page).
    const native = nativePlugin(fn);
    // The I18n plugin always has options (`defaultLanguage`): its `page.lang` runs here, its
    // filters (which need 11ty's content map) are Brrrty's own (see `runI18n`).
    if (native === "i18n") return enqueue({ plugin, fn, options, native, namespace: activeNamespace });
    // HtmlBasePlugin's options that spell out its defaults (`baseHref: "/"`, `extensions: "html"`)
    // change nothing, so they are the same as none.
    const noOptions = !(options && Object.keys(options).length > 0) || (native === "htmlbase" && htmlBaseDefaults(options));
    if (native && noOptions) {
      // Decided when plugins run, once `pathPrefix` is known.
      return enqueue({ plugin, fn, options, native, namespace: activeNamespace });
    }
    if (options && options.immediate) return runPlugin(fn, options);
    return enqueue({ plugin, fn, options, namespace: activeNamespace });
  };
  // The filters of a plugin Brrrty runs itself, recorded among the config's in the order they are
  // added, so that `filterWinners` settles each name by one list. Brrrty has the filters; `fn`, for
  // the config to call, asks it for them.
  const pluginFilterNames = new Set();
  const addNativeFilters = (filters) => {
    for (const { name, engine = "all", async = false } of filters) {
      pluginFilterNames.add(name);
      const f = { kind: "nativeFilter", name: namespaced(name), engine, fn: builtInWrapper(name) };
      if (async) nunjucksAsync.add(f);
      functions.push(f);
    }
  };
  // 11ty 3's `addPlugin` skips a plugin that is `unique` when the queue has it, also further on:
  // one added while a plugin runs isn't put in the queue, so it runs every time.
  const uniquePlugins = () => !(writeWrapper.major() < 3);
  const pluginName = (plugin) => plugin?.eleventyPackage || (typeof plugin === "function" ? plugin.name : typeof plugin?.configFunction === "function" ? plugin.configFunction.name : undefined);
  const inQueue = (is) => uniquePlugins() && queue.some(is);
  const addHtmlBaseFilters = () => addNativeFilters(HTML_BASE_FILTERS);
  // What the RSS package's plugins add. Both add the HTML `<base>` plugin first, and `feedPlugin`
  // the plugin with the filters.
  const addRssFilters = ({ kind, version }) => {
    const nestHtmlBase = () => {
      if (!inQueue((q) => nativePlugin(q.fn) === "htmlbase")) addHtmlBaseFilters();
    };
    const filtersPlugin = () => {
      nestHtmlBase();
      addNativeFilters(RSS_FILTERS);
      if (rssFeedFilters(version)) addNativeFilters(RSS_FEED_FILTERS);
    };
    if (kind !== "feed") return filtersPlugin();
    nestHtmlBase();
    if (!inQueue((q) => packageOf(q.fn)?.native === "rss" && packageOf(q.fn).kind === "filters")) filtersPlugin();
    if (!rssFeedFilters(version)) addNativeFilters([{ name: "eleventyFeedHead" }]);
  };
  // Runs one plugin: Brrrty's own version when it has one, else the plugin itself (`top`: from a
  // fresh macrotask, see `fromMacrotask`; a nested one runs in place, as 11ty's does).
  const executePlugin = ({ fn, options, native }, top) => {
    if (native === "i18n") {
      calls.native(fn, options, activeNamespace);
      runI18n(fn, options);
      return;
    }
    // Native HtmlBase carries the `pathPrefix` itself, or an empty `baseHref`; any other one
    // is another base, so the real plugin runs and its `addUrlTransform` call is refused.
    const emptyHref = native === "htmlbase" && options?.baseHref === "";
    const base = options && "baseHref" in options ? options.baseHref : proxy.pathPrefix;
    const otherBase = native === "htmlbase" && !emptyHref && base !== resolved("pathPrefix");
    if (native && !otherBase) {
      if (native === "htmlbase") {
        addHtmlBaseFilters();
        // 11ty adds the plugin once, so the first call's `baseHref` stands.
        if (emptyHref && !values.nativePlugins?.includes(native)) values.htmlBaseEmptyHref = true;
      }
      // 11ty 2's has no filter.
      if (native === "render" && uniquePlugins()) addNativeFilters([{ name: "renderContent", async: true }]);
      (values.nativePlugins ||= []).push(native);
      (values.nativeOrder ||= []).push({ name: native, seq: seq++ });
      calls.native(fn, options, activeNamespace);
      return;
    }
    // The rss and syntaxhighlight packages: Brrrty's own version, when it is byte-identical
    // for the installed version and the options are plain data it reads (`init`, functions
    // and the rss filters' options are not).
    const pkg = native ? null : packageOf(fn);
    if (pkg) {
      const given = optionsRead(pkg, options);
      // Bundle 3's `transforms` go to `addBundle`, which refuses them by name. Bundle 1.x runs its
      // own as config JS, so there they stay with the options that decide that.
      const bundle3 = pkg.native === "bundle" && bundleMajor(pkg.version) === 3 && given;
      const { transforms, ...rest } = bundle3 || {};
      const data = bundle3 ? rest : given;
      const plain = given === undefined || given === null || (typeof given === "object" && !Array.isArray(given) && !holdsFunction(data) && !("init" in given));
      const filtersWithOptions = pkg.kind === "filters" && options && Object.keys(options).length > 0;
      const unknown = plain && pkg.kind !== "filters" && given ? Object.keys(data).find((k) => !pkg.keys.includes(k)) : undefined;
      const twice = pkg.native === "syntaxhighlight" && values.nativePackages?.some((p) => p.name === "syntaxhighlight");
      const prism = pkg.versions?.[pkg.version]?.prism;
      if (!pkg.ok(pkg.version)) {
        (values.untestedPlugins ||= []).push({ name: pkg.name, version: pkg.version, tested: pkg.tested, kind: pkg.kind });
      } else if (prism && !prism.test(pkg.prism)) {
        (values.untestedPlugins ||= []).push({ name: pkg.name, version: pkg.version, prism: pkg.prism, kind: pkg.kind });
      } else if (unknown !== undefined || twice) {
        (values.untestedPlugins ||= []).push({ name: pkg.name, version: pkg.version, kind: pkg.kind, option: unknown, twice: !!twice });
      } else if (pkg.native === "bundle" && plain) {
        // 11ty's plugin body: `hoist: hoistDuplicateBundlesFor.includes(name)`, the list defaulting to `[]`.
        const list = Array.isArray(options?.hoistDuplicateBundlesFor) ? options.hoistDuplicateBundlesFor : [];
        // Every option the plugin body passes (`toFileDirectory` defaults to "bundle"), so the default bundles are 11ty's.
        // 1.x never registers a bundle manager with 11ty, so nothing is pruned for it (`v1`).
        const v1 = bundleMajor(pkg.version) === 1;
        for (const b of ["css", "js", "html"]) calls.add("addBundle", [b], activeNamespace);
        // Bundle 3's plugin body adds `getBundle` again, over its own lists.
        if (!v1) getBundleOf = 3;
        for (const b of ["css", "js", "html"]) methods.addBundle(b, { hoist: list.includes(b), outputFileExtension: b, shortcodeName: b, toFileDirectory: "bundle", transforms, v1 });
        // The plugin body adds its two after the bundles'.
        for (const n of ["getBundle", "getBundleFileUrl"]) onThis(n);
        return;
      } else if (plain && !filtersWithOptions && (pkg.native !== "rss" || proxy.pathPrefix === "/")) {
        (values.nativePackages ||= []).push({ name: pkg.native, kind: pkg.kind, version: pkg.version, prism: pkg.prism, eleventy: pkg.eleventy, options: given ?? {} });
        if (pkg.native === "rss") addRssFilters(pkg);
        if (pkg.native === "syntaxhighlight") {
          highlighterSource = (stub) => fn(stub, options);
          lazyDiffPlugin = pkg.versions[pkg.version].lazyDiffPlugin;
          highlighterPackage = pkg;
          // Its `addJavaScriptFunction("highlight", ...)`, in order with the config's functions.
          functions.push({ kind: "nativeHighlight", name: namespaced("highlight") });
        }
        calls.native(fn, options, activeNamespace);
        return;
      }
    }
    return top ? writeWrapper.config(() => runPlugin(fn, options), fromMacrotask) : runPlugin(fn, options);
  };
  // 11ty 3.1.8 `UserConfig.resolvePlugin(name)`: one of 11ty's bundled plugins by import path
  // (the I18n plugin as a promise), else an error. The functions are 11ty's own, so
  // `addPlugin` tells them apart by `nativePlugin`.
  const BUNDLED = {
    "@11ty/eleventy/html-base-plugin": "HtmlBasePlugin.js",
    "@11ty/eleventy/render-plugin": "RenderPlugin.js",
    "@11ty/eleventy/inputpath-to-url-plugin": "InputPathToUrl.js",
    "@11ty/eleventy/i18n-plugin": "I18nPlugin.js",
  };
  const htmlBaseStandIn = function eleventyHtmlBasePlugin(c, options = {}) {
    c.addFilter("addPathPrefixToFullUrl", (url) => url);
    c.htmlTransformer.addUrlTransform(["html"], (url) => url, { priority: -1, options });
  };
  htmlBaseStandIn.eleventyPackage = "@11ty/eleventy/html-base-plugin";
  htmlBaseStandIn.eleventyPluginOptions = { unique: true };
  methods.resolvePlugin = (name) => {
    const file = BUNDLED[name];
    if (!file) throw new Error(`Invalid name "${name}" passed to resolvePlugin. Valid options: ${Object.keys(BUNDLED).join(", ")}`);
    // Without 11ty's own file (not installed, or not loadable on this Node) the HTML base plugin
    // is Brrrty's stand-in: `nativePlugin` knows it by name and source, and with options it runs
    // and records `addUrlTransform` as unsupported, as the real one would.
    const standIn = () => (name === "@11ty/eleventy/html-base-plugin" ? htmlBaseStandIn : notedAt(`resolvePlugin ("${name}")`));
    let dir;
    try {
      dir = path.join(path.dirname(requireHere.resolve("@11ty/eleventy")), "Plugins");
    } catch {
      return standIn();
    }
    const target = path.join(dir, file);
    const pick = (m) => (m && m.default ? m.default : m);
    if (name.endsWith("i18n-plugin")) return import(pathToFileURL(target).href).then(pick);
    try {
      return pick(createRequire(target)(target));
    } catch {
      return standIn();
    }
  };
  // 11ty's `getFilter(name)`: the filter a config added (the last of that name), else
  // 11ty's own `slugify` (`@sindresorhus/slugify` with `decamelize: false`, as `@11ty/eleventy`
  // resolves it); undefined for any other name, as 11ty returns for an unknown filter.
  let builtInSlugify;
  // What 11ty keeps in `universal.<map>`: only the engine-less methods (`addFilter`,
  // `addShortcode`, `addPairedShortcode` and their async forms), the last of a name winning.
  // `getFilter`, `getFilters`, `getShortcodes` and `getPairedShortcodes` all read this one map.
  const universal = (kind) => {
    const out = Object.create(null);
    for (const f of [...functions, ...addedLate]) {
      if ((f.kind === kind || (kind === "filter" && f.kind === "nativeFilter")) && f.engine === "all") out[f.name] = f.fn;
    }
    return out;
  };
  const javascriptFunctions = () => {
    const out = Object.create(null);
    for (const f of [...functions, ...addedLate]) if (f.kind === "filter" && f.engine === "javascript") out[f.name] = f.fn;
    return out;
  };
  methods.getFilter = (name) => {
    const found = universal("filter")[name] || javascriptFunctions()[name];
    if (found) return found;
    if (name !== "slugify" || !EARLY_BUILT_INS.has(name)) return getFilterOf(name);
    if (builtInSlugify === undefined) {
      let sluggish;
      try {
        const eleventyDir = path.dirname(requireHere.resolve("@11ty/eleventy"));
        const loaded = createRequire(path.join(eleventyDir, "brrrty-resolve.js"))("@sindresorhus/slugify");
        sluggish = loaded && loaded.default ? loaded.default : loaded;
      } catch {
        sluggish = null;
      }
      builtInSlugify = typeof sluggish === "function" ? (str, options = {}) => sluggish("" + str, Object.assign({ decamelize: false }, options)) : null;
    }
    return builtInSlugify === null ? getFilterOf(name) : builtInSlugify;
  };
  methods.addPassthroughCopy = function (input, options = {}) {
    // A `filter` that isn't globs (a function, a regular expression) may not survive the trip to
    // Brrrty, which must still see that there is one: it gets a number, which it refuses.
    const filter = options?.filter;
    const globs = (v) => typeof v === "string" || (Array.isArray(v) && v.every((g) => typeof g === "string"));
    if (filter && !globs(filter)) options = { ...options, filter: 0 };
    if (typeof input === "string") {
      values.passthroughCopy.push({ input, output: true, options });
    } else {
      for (const [from, to] of Object.entries(input)) values.passthroughCopy.push({ input: from, output: to, options });
    }
    return this;
  };
  methods.addLayoutAlias = function (from, to) {
    (values.layoutAliases ||= {})[String(from)] = String(to);
    return this;
  };
  // `setLibrary("md", lib)` and `amendLibrary("md", fn)`: the site's markdown-it renders its
  // Markdown, in Node (see `markdownRunner`). Other engines' libraries stay unsupported.
  let markdownLibrary;
  const markdownAmendments = [];
  // Brrrty highlights fenced code natively when it runs the syntax highlighting plugin itself; the
  // site's own markdown-it needs the plugin's own `highlight(str, lang)`, which this finds by
  // running the installed plugin against a config that keeps only `addMarkdownHighlighter`.
  let highlighterSource;
  // The installed plugin loads Prism's diff plugin only at some `diff-` block, so `diff` code
  // depends on page order. Brrrty checks the fences of the Markdown (`library_markdown`); `diff`
  // code a library highlights from anywhere else is refused.
  let lazyDiffPlugin = false;
  // The installed plugin, with the `require` that loads its `prismjs` (see `packageOf`).
  let highlighterPackage;
  // YAML in its Prism, once the config has loaded (see `watchYaml`).
  let yamlWatch;
  // A plugin's own `addMarkdownHighlighter(fn)` call (a plugin that runs, not one Brrrty ports).
  let markdownHighlighter;
  methods.addMarkdownHighlighter = (fn) => {
    markdownHighlighter = fn;
  };
  // `elsewhere`: the plugin's highlighter ran outside of a page's Markdown, in a filter that shares
  // the library, say. That changes its Prism where Brrrty doesn't see it.
  // `yaml`: whether a page 11ty renders before the one in hand loaded YAML.
  const rendering = { source: "", running: false, elsewhere: false, yaml: false };
  // The last one given, as 11ty's `eleventyConfig.markdownHighlighter` holds it.
  const findHighlighter = () => markdownHighlighter || pluginHighlighter();
  const pluginHighlighter = () => {
    if (!highlighterSource) return undefined;
    let found;
    const stub = new Proxy({}, {
      get: (_, key) => (key === "addMarkdownHighlighter" ? (fn) => { found = fn; } : () => {}),
    });
    const before = yamlWatch?.hooks();
    if (yamlWatch) yamlWatch.starting = true;
    try {
      highlighterSource(stub);
    } finally {
      if (yamlWatch) {
        yamlWatch.starting = false;
        // The first time Markdown is loaded is counted already.
        const added = yamlWatch.hooks() - before;
        yamlWatch.reloads.times += before === 0 ? Math.max(0, added - 1) : added;
      }
    }
    if (!found) return found;
    found = followFrontMatter(found, highlighterPackage, rendering, () => yamlWatch);
    return (code, language, ...rest) => {
      if (!rendering.running) rendering.elsewhere = true;
      if (!lazyDiffPlugin) return found(code, language, ...rest);
      const name = String(language ?? "").split("/")[0];
      if (/^diff(?:-|$)/.test(name) && !fenceNames(rendering.source, name)) {
        throw new Error(`the library highlights code in \`${name}\` that no fence names, and with this version of the syntaxhighlight plugin what 11ty writes for it depends on the order it renders pages in`);
      }
      return found(code, language, ...rest);
    };
  };
  // `setLibrary("njk", env)`: the site's own Nunjucks environment renders every Nunjucks template,
  // in Node (see `njkRunner`).
  let njkEnvironment;
  methods.setLibrary = (name, lib) => {
    if (String(name).toLowerCase() === "njk") {
      if (!lib || typeof lib.renderString !== "function") throw new Error('setLibrary("njk", env): the library needs a `renderString(source, data)` method (a `nunjucks.Environment`)');
      njkEnvironment = lib;
      return;
    }
    if (String(name).toLowerCase() !== "md") return notedAt("setLibrary");
    if (!lib || typeof lib.render !== "function") throw new Error('setLibrary("md", lib): the library needs a `render(source, env)` method');
    markdownLibrary = lib;
  };
  methods.amendLibrary = (name, fn) => {
    if (String(name).toLowerCase() !== "md") return notedAt("amendLibrary");
    if (typeof fn !== "function") throw new Error('amendLibrary("md", fn): fn must be a function');
    markdownAmendments.push(fn);
  };
  // `addLiquidTag(name, (liquid) => ({ parse, render }))`: a template that uses the tag renders in
  // Node, with the site's own LiquidJS (see `liquidRunner`).
  const liquidTags = [];
  methods.addLiquidTag = (name, fn) => {
    if (typeof fn !== "function") {
      throw new Error(`EleventyConfig.addLiquidTag expects a callback function to be passed in for ${name}: addLiquidTag(name, function(liquidEngine) { return { parse: …, render: … } })`);
    }
    const tag = { name: namespaced(name), fn, at: configPlace() };
    // 11ty keeps tags in an object: a later one of a name takes the earlier one's place.
    const same = liquidTags.findIndex((t) => t.name === tag.name);
    if (same === -1) liquidTags.push(tag);
    else liquidTags[same] = tag;
  };
  let markdownRun;
  const runMarkdown = () => (markdownRun ??= markdownRunner(markdownLibrary, markdownAmendments, findHighlighter, rendering, () => yamlWatch));
  // 11ty's `addNunjucksGlobal(name, value)`: a Nunjucks global in every Nunjucks template. A
  // function stays in this runtime as a handle; templates call it as they call a function in data.
  methods.addNunjucksGlobal = (name, value) => {
    (values.nunjucksGlobals ||= []).push({ name: namespaced(name), value });
  };
  // `addDateParsing(callback)`: 11ty's `Template.getMappedDate` calls each one with `this = { page }`
  // and the page's `date` (undefined if it has none); a truthy return replaces it for the next.
  // `runDateParsing` gives back the value to date the page by, as 11ty reads it next.
  // 11ty 3.1.8 `UserConfig.addUrlTransform`, run as its `TemplatePermalink.toHref` does:
  // each gets the page's URL and the `urlStem` of what the ones before it gave, and `undefined`
  // or `null` keeps that.
  const urlTransforms = [];
  methods.addUrlTransform = (callback) => {
    if (typeof callback !== "function") return notedAt("addUrlTransform (without a function)");
    urlTransforms.push(callback);
  };
  // 11ty's `TemplatePermalink.normalizePathToUrl` and `getUrlStem`.
  const pathToUrl = (p) => {
    for (const tail of ["/index.html", "/index/", "/index"]) {
      if (p.endsWith(tail)) return `${p.slice(0, -tail.length)}/`;
    }
    return p;
  };
  const urlStem = (p) => pathToUrl(p.endsWith(".html") ? p.slice(0, -".html".length) : p);
  const runUrlTransforms = (outputPath) => {
    const url = pathToUrl(outputPath);
    let current = outputPath;
    for (const transform of urlTransforms) {
      const got = transform({ url, urlStem: urlStem(current) }) ?? current;
      // 11ty stops on these too (`endsWith` is not a function), but for `false` and `0`.
      if (typeof got !== "string") {
        const what = typeof got?.then === "function" ? "a Promise" : `a ${typeof got}`;
        if (typeof got?.then === "function") got.then(undefined, () => {});
        throw new Error(`it gave ${what} for ${url}, not a URL`);
      }
      current = got;
    }
    return pathToUrl(current);
  };
  // 11ty 3.1.8 `UserConfig`'s no-ops "for backwards compat".
  for (const name of ["addHandlebarsHelper", "addHandlebarsShortcode", "addPairedHandlebarsShortcode", "setPugOptions", "setEjsOptions"]) {
    methods[name] = () => {};
  }
  const dateParsers = [];
  methods.addDateParsing = (callback) => {
    if (typeof callback !== "function") throw new Error("addDateParsing expects a function argument.");
    dateParsers.push(callback);
  };
  const runDateParsing = async (date, page, inputPath) => {
    let value = date;
    let changed = false;
    for (const fn of dateParsers) {
      let ret;
      try {
        // Awaited on purpose: 11ty doesn't await (an async callback makes it refuse the date), Brrrty
        // builds the page, which is lenient where 11ty errors.
        ret = await fn.call({ page }, value);
      } catch (e) {
        throw new Error(`An \`addDateParsing\` callback encountered an error for ${inputPath}: ${e?.message ?? e}`);
      }
      if (ret) {
        value = ret;
        changed = true;
      }
    }
    if (changed && value?.constructor?.name === "DateTime") value = value.toJSDate();
    return changed ? { changed, value } : { changed };
  };
  methods.addGlobalData = function (name, data) {
    values.globalData ||= {};
    values.globalData[namespaced(name)] = data;
    return this;
  };
  // `addPreprocessor(name, fileExtensions, callback)`: run in Node by `runPreprocessors` on the
  // pages whose input path ends in one of the extensions.
  let preprocessors = 0;
  methods.addPreprocessor = (name, exts, fn) => {
    const filters = Array.isArray(exts) ? exts : typeof exts === "string" ? exts.split(",") : [];
    if (typeof fn !== "function" || !filters.length || !filters.every((f) => typeof f === "string")) return notedAt("addPreprocessor");
    preprocessors++;
    functions.push({ kind: "preprocessor", name: namespaced(name), extensions: filters.map((f) => (f[0] === "." || f === "*" ? f : "." + f)), fn });
  };
  // `addCollection(name, callback)`: the callback runs once per build with 11ty's
  // `TemplateCollection` API over the items Brrrty hands it (`items` in the order they
  // were added, `sorted` indexes by date then input path, `tags` of each item). Only
  // the calls whose answer Brrrty can give are modelled; the rest throw a named error.
  const collectionNames = new Set();
  // What each collection last returned, and the lists in it with their order then: 11ty hands
  // every reader the same lists, so a later callback that sorts one in place changes the earlier
  // collection too. Brrrty takes each result when its callback returns, so a list sorted since
  // (a `getFilteredByGlob` one) is sent again with the later result (see `followed`), and any
  // other change is refused rather than write what the collection held before.
  const returned = new Map();
  // The lists `getFilteredByGlob` gave.
  const globLists = new WeakSet();
  const sameOrder = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);
  // Whether `a` holds what `b` does, in any order.
  const sameMembers = (a, b) => {
    if (a.length !== b.length) return false;
    const count = new Map();
    for (const x of b) count.set(x, (count.get(x) || 0) + 1);
    for (const x of a) {
      const n = count.get(x);
      if (!n) return false;
      count.set(x, n - 1);
    }
    return true;
  };
  // Every list each collection's callback was given in its last call, by the collection: a getter
  // may reorder one that no result holds. Past `MAX_GIVEN` entries in all for one callback (one
  // that lists every page for each page) no more are noted, as they would fill the memory.
  const listsGiven = new Map();
  const MAX_GIVEN = 5_000_000;
  // Runs `read`, which reads the getters of collections' results for Brrrty, where 11ty reads none
  // yet: a list that reorders is put back as it was. Gives what `read` gave, and whether it
  // reordered any. `lists`: those of a result that isn't in `returned` yet.
  const leavingNoTrace = (read, lists = []) => {
    const known = new Set(lists);
    for (const was of returned.values()) for (const list of was.lists.keys()) known.add(list);
    for (const given of listsGiven.values()) for (const list of given.lists) known.add(list);
    const before = Array.from(known, (list) => [list, list.slice()]);
    let moved = false;
    try {
      const gave = read(before);
      return { gave, moved: before.some(([list, order]) => !sameOrder(list, order)) };
    } finally {
      for (const [list, order] of before) {
        if (sameOrder(list, order)) continue;
        list.length = 0;
        for (const x of order) list.push(x);
      }
    }
  };
  // What a result with getters would be sent as now, time passing aside, to compare with later: by
  // the encoder, so that whatever it takes is compared. Null where reading it throws.
  const sentAs = (was) => {
    try {
      return leavingNoTrace(() => atFixedTime(() => JSON.stringify(encodeValue(was.value, register, false, false, null, null, "none")))).gave;
    } catch {
      return null;
    }
  };
  // The lists in a collection's result: itself, and any inside plain objects and lists of the
  // site's own. A collection item is a view of Brrrty's (a Proxy), whose changes are noted
  // where they are made.
  // `getters`: whether one of those objects has a getter. None is read here: what it gives is sent
  // again with each later result (see `followed`).
  let resultsRecorded = 0;
  const listsIn = (value) => {
    const lists = new Map();
    let getters = false;
    // The objects that have one.
    const holders = new WeakSet();
    const seen = new Set();
    const todo = [value];
    while (todo.length) {
      const v = todo.pop();
      if (v === null || typeof v !== "object" || utilTypes.isProxy(v) || seen.has(v)) continue;
      seen.add(v);
      if (Array.isArray(v)) {
        lists.set(v, v.slice());
        for (const x of v) todo.push(x);
        // Its other properties too (`list.want = []`), which come after the indexes.
        const keys = Object.keys(v);
        for (let i = keys.length - 1; i >= 0 && !/^(?:0|[1-9]\d*)$/.test(keys[i]); i--) {
          const d = ownDescriptor(v, keys[i]);
          if (d && "value" in d) todo.push(d.value);
        }
      } else if (isPlainObject11ty(v)) {
        // The getters of a stand-in are Brrrty's (an item and its data).
        const standIn = unwrapProxy(v) !== v;
        for (const k of Object.keys(v)) {
          const d = ownDescriptor(v, k);
          if (d && "value" in d) todo.push(d.value);
          else if (d && d.get && !standIn && !trapGetters.has(d.get)) {
            getters = true;
            holders.add(v);
          }
        }
      }
    }
    return { lists, getters, holders };
  };
  // The earlier collections whose lists were sorted since they were returned, or that have
  // getters, as `[name, value]`.
  // Once sorted, a collection is sent with every later result: Brrrty may not have been able to
  // use the one that would have carried it. A `trial` call is one 11ty doesn't make, so it may
  // sort none (`last` is each list's order when a callback last returned).
  const followed = (name, trial) => {
    const out = [];
    for (const [other, was] of returned) {
      if (other === name || was.dropped) continue;
      for (const [list, order] of was.lists) {
        if (trial) {
          if (sameOrder(list, was.last.get(list) ?? order)) continue;
          throw new Error(`this callback sorts in place a list that collection \`${other}\` returned, and its result may follow the order 11ty added the pages in`);
        }
        was.last.delete(list);
        if (sameOrder(list, order)) continue;
        if (!globLists.has(list) || !sameMembers(list, order)) {
          throw new Error(`this callback, or one before it, changed in place (a sort, reverse or splice) an array that collection \`${other}\` returned; 11ty shows that change in \`${other}\` too, and Brrrty only follows a sort or reverse of a \`getFilteredByGlob\` list: change a copy instead (\`[...list]\`)`);
        }
        was.sorted = true;
        was.last.set(list, list.slice());
      }
      // 11ty runs a getter when a page reads it, so what it gives after this callback is sent: always,
      // as only reading it could tell whether that is something else. A trial's result carries none.
      if (was.getters) {
        if (trial && sentAs(was) !== was.before) {
          throw new Error(`this callback, or one before it, changed what a getter in collection \`${other}\` gives, and its result may follow the order 11ty added the pages in`);
        }
        was.sorted = true;
        if (!trial) was.before = undefined;
      }
      if (was.sorted && !trial) out.push([other, was.value]);
    }
    return out;
  };
  // Looks at the lists the collections other than `name` returned, and gives a function that names
  // those changed since. A callback that fails gives Brrrty no result to carry a new order, so
  // Brrrty must know which earlier collections it no longer has as 11ty does.
  const changedSince = (name) => {
    const before = [...returned]
      .filter(([other, was]) => other !== name && !was.dropped)
      .map(([other, was]) => {
        // As it was last sent: a trial that failed may have changed it since.
        if (was.getters && was.before === undefined) was.before = sentAs(was);
        return [other, was, was.before, [...was.lists.keys()].map((list) => [list, list.slice()])];
      });
    return () => before
      .filter(([, was, text, lists]) => was.dropped || lists.some(([list, order]) => !sameOrder(list, order)) || (was.getters && sentAs(was) !== text))
      .map(([other]) => other);
  };
  // What is wrong with sending a result with getters, or null.
  const cannotSend = (was) => {
    try {
      const { gave, moved } = leavingNoTrace(() => atOneTime(() => JSON.stringify(encodeValue(was.value, register, false, false, null, null, "none"))));
      return moved ? "moves" : gave.includes(REFUSED_PART) ? "refused" : null;
    } catch {
      return "throws";
    }
  };
  // How a part Brrrty refuses begins in an encoded text; a string has no bare quote.
  const REFUSED_PART = '{"$x":';
  // Runs `encode`, which makes the text of the result of `name` and of the earlier ones sent with it.
  // A getter that reorders a list when it is read is refused: what a page then shows follows how
  // often pages read it. (One that has it back after the two reads of the encoder isn't seen.)
  // One that can't be sent is `dropped`: Brrrty has no value for it any more (see `changedSince`),
  // and sent again it would only fail each later collection.
  const sending = (name, encode) => {
    const read = [...returned].filter(([, was]) => was.getters && !was.dropped);
    if (read.length === 0) return encode();
    let sent = null;
    let threw = null;
    try {
      sent = leavingNoTrace((before) => {
        // A getter that reverses its list is back after two reads, as Nunjucks makes them, but not
        // after the one of any other template.
        const orders = new Map(before);
        readOnceProbe = (holder, got) => {
          const order = orders.get(got);
          if (order === undefined || sameOrder(got, order)) return null;
          const other = read.find(([, was]) => was.holders.has(holder))?.[0] ?? name;
          return `getter of collection \`${other}\` reorders a list each time it is read (only Nunjucks reads it twice: reorder a copy instead, \`[...list]\`)`;
        };
        try {
          return atOneTime(encode);
        } finally {
          readOnceProbe = null;
        }
      });
      if (!sent.moved && !sent.gave.includes(REFUSED_PART)) return sent.gave;
    } catch (e) {
      threw = e;
    }
    const wrong = read.map(([other, was]) => ({ other, was, why: cannotSend(was) })).filter(({ why }) => why !== null);
    for (const { was } of wrong) was.dropped = true;
    const moving = wrong.filter(({ why }) => why === "moves").map(({ other }) => other);
    const refuse = (why) => {
      throw Object.assign(new Error("a getter can't be sent"), { brrrtyRefusal: why });
    };
    if (moving.length > 0 || sent?.moved) {
      const whose = moving.includes(name) || moving.length === 0 ? "has" : `comes with collection \`${moving[0]}\`, which has`;
      refuse(`${whose} a getter that reorders a list when it is read, so what a page shows depends on how often pages read it: reorder a copy instead (\`[...list]\`)`);
    }
    if (threw !== null) throw threw;
    const earlier = wrong.find(({ other }) => other !== name);
    if (earlier) refuse(`comes with collection \`${earlier.other}\`, where a getter now gives something that can't cross from JavaScript to Brrrty exactly`);
    return sent.gave;
  };
  // Like `changedSince`, for what a callback that failed wrote inside: gives a function that names
  // the earlier collections that hold one of the `stale` objects, or with `null` all of them. Not
  // by way of the items or their data (`items`), which are made anew where they changed.
  const heldSince = (name) => {
    const before = [...returned].filter(([other]) => other !== name);
    return (stale, items) => {
      if (stale === null) return before.map(([other]) => other);
      return before.filter(([, was]) => reachesAny(was.value, stale, items)).map(([other]) => other);
    };
  };
  // The lists and objects callbacks wrote onto items, with their text when last sent: they stay the
  // callback's own, so a later callback may change one where it is.
  const writtenObjects = new Map();
  // The keys written onto items that Brrrty lacks a value for, which it may refuse to take: such a
  // write is sent every time.
  const lacked = new Set();
  // A name for each item, for the text of a value that links to it.
  const itemNames = new WeakMap();
  let itemsNamed = 0;
  // Follows what a callback writes onto the items it was given: `outputPath`, properties of its
  // own (`p.year = 2020`: plain values), and the values of keys of `data`: plain ones, and links to other items (`p.data.prevPost = posts[i - 1]`), which
  // cross as the items they are. 11ty hands out the live pages, so those reach the page that is written; here
  // they land on the worker's one copy of the item, which every later callback is given too, and
  // are sent with the callback's result as `[index, in data, key, value]`.
  // Notes as written each key the source of `fn` sets, on every one of `items`: for a call for
  // writes that may not have got to all of them. Over-approximate, and blind to a key that is
  // computed, set by another function or set with no assignment.
  const noteAssigned = (fn, items) => {
    const member = String.raw`(?:\??\.\s*[A-Za-z_$][\w$]*|(?:\?\.)?\[[^\[\]]*\])`;
    const assign = String.raw`(?:=(?![=>])|(?:[-+*\/%&|^]|\*\*|<<|>>>?|&&|\|\||\?\?)=|\+\+|--)`;
    const written = new RegExp(String.raw`(?:\+\+|--|\bdelete\s)\s*[A-Za-z_$][\w$]*(${member}+)|(${member}+)(?=\s*${assign})`, "g");
    const names = new RegExp(String.raw`\.\s*([A-Za-z_$][\w$]*)|\[\s*(["'\x60])([^"'\x60\\]*)\2\s*\]`, "g");
    const places = items.map((item) => {
      const raw = unwrapProxy(item);
      return [raw, dataNow(raw)];
    });
    for (const [whole, before, after] of String(fn).matchAll(written)) {
      // `p.data.k` is a key of the data; `d.k` may be one of either.
      let inData = /^\s*(\+\+|--|delete\s)?\s*data\b/.test(whole);
      for (const [, dotted, , quoted] of (before ?? after).matchAll(names)) {
        const key = dotted ?? quoted;
        if (key === "data") {
          inData = true;
          continue;
        }
        for (const [item, data] of places) {
          if (!inData) S().lost.log.push({ target: item, key });
          if (data !== null) S().lost.log.push({ target: data, key });
        }
      }
    }
  };
  // `trial`: nothing of the call is sent, only whether it changed anything.
  const writeFollower = (items, trial) => {
    const written = new Map();
    let places = null;
    const placesOf = () => {
      if (places !== null) return places;
      places = new Map();
      items.forEach((item, i) => {
        const raw = unwrapProxy(item);
        places.set(raw, { i, data: false });
        const d = ownDescriptor(raw, "data");
        if (d && isObject(d.value)) places.set(unwrapProxy(d.value), { i, data: true });
      });
      return places;
    };
    // Text, numbers, dates, items, and lists and plain objects of them. An item's `data` or
    // `page` on its own can't cross as the live object it is. `known`: the lists and objects found
    // to be so already, as one list may be written onto every page. Without `links`, no items:
    // Brrrty makes a link anew only where it is in `data`. With `named`, also a page that isn't one
    // of `items` but was linked to by an earlier call: a try may lack it, and a page that was sent
    // again since is another object here. That does to tell whether a value is as it was, not to send it.
    const followable = (v, known, links, named = false, inside = new Set()) => {
      if (v === null || typeof v !== "object") return typeof v !== "function" && typeof v !== "symbol" && typeof v !== "bigint";
      v = unwrapProxy(v);
      const at = placesOf().get(v);
      if (at !== undefined) return links && !at.data;
      if (named && itemNames.has(v)) return links;
      if (known.has(v)) return true;
      if (inside.has(v) || utilTypes.isProxy(v) || isItem(v)) return false;
      if (isDateValue(v)) return true;
      if (!Array.isArray(v) && !isPlainObject11ty(v)) return false;
      inside.add(v);
      const ok = Reflect.ownKeys(v).every((k) => {
        const d = ownDescriptor(v, k);
        return typeof k === "string" && "value" in d && followable(d.value, known, links, named, inside);
      });
      inside.delete(v);
      if (ok) known.add(v);
      return ok;
    };
    // The text of a followable value, an item in it by its name.
    const textOf = (value) => JSON.stringify(value, (k, v) => {
      const raw = isObject(v) ? unwrapProxy(v) : v;
      if (!isObject(raw) || !(placesOf().has(raw) || itemNames.has(raw))) return v;
      if (!itemNames.has(raw)) itemNames.set(raw, ++itemsNamed);
      return { "brrrty:item": itemNames.get(raw) };
    });
    // What was followable when written: `done` looks at all of it again.
    const checked = new WeakSet();
    const checkedOwn = new WeakSet();
    const add = (id, at, key, value) => {
      written.delete(id);
      written.set(id, [at.i, at.data, key, value]);
      // No text yet: `done` sends it, as it is by then.
      // An item is only its name.
      if (isObject(value) && !placesOf().has(value)) writtenObjects.set(id, { at, key, value, text: null });
      else writtenObjects.delete(id);
    };
    return {
      any: () => written.size > 0,
      // What a write of `key` on `target` sets, when it is one onto an item.
      names(target, key) {
        const at = placesOf().get(target);
        return at === undefined ? null : `${at.data ? "data." : ""}${String(key)}`;
      },
      follows(target, key, value) {
        const at = placesOf().get(target);
        if (at === undefined || typeof key !== "string") return false;
        if (at.data) {
          if (REREAD.has(key) || !followable(value, checked, true)) return false;
        } else if (key === "outputPath") {
          if (typeof value !== "string") return false;
        } else if (ITEMS_OWN.has(key) || key in Object.prototype || !followable(value, checkedOwn, false)) {
          return false;
        }
        const id = `${at.i} ${at.data} ${key}`;
        const now = ownDescriptor(target, key);
        if (now && !("value" in now)) lacked.add(id);
        // The page has this value already. (What changed inside a list or object, `done` sees.)
        if (now && "value" in now && Object.is(now.value, value) && !lacked.has(id)) return true;
        add(id, at, key, value);
        return true;
      },
      // Every write of the call, and the earlier values it changed where they are.
      done() {
        // By whether it is to be sent, and whether a link can be in it.
        const known = [new WeakSet(), new WeakSet(), new WeakSet(), new WeakSet()];
        const texts = new Map();
        for (const [id, was] of writtenObjects) {
          const { at, key, value } = was;
          // Looked at for each place it is in: an item's own property can't hold a link.
          const check = (sent) => {
            if (followable(value, known[2 * Number(sent) + Number(at.data)], at.data, !sent)) return;
            throw new Error(`a callback put something in \`${at.data ? "data." : ""}${key}\` of a page that Brrrty can't follow, after it wrote it there`);
          };
          check(false);
          let now = texts.get(value);
          if (now === undefined) {
            // Brrrty reads it here, not the callback. That something in it may be old matters only
            // when it is sent.
            const before = S().refusedInCall;
            const text = textOf(value);
            texts.set(value, (now = { text, refused: S().refusedInCall }));
            S().refusedInCall = before;
          }
          if (now.text === was.text) continue;
          if (!trial) {
            check(true);
            S().refusedInCall ??= now.refused;
          }
          was.text = now.text;
          written.set(id, [at.i, at.data, key, value]);
        }
        return [...written.values()];
      },
    };
  };
  // What a result holds now, to compare with a later one: lists, plain objects (with the order of
  // their keys), Maps and dates are copied, since a callback may fill the same one again, and
  // anything else, a collection item included, stands for itself.
  const copyOf = (value, seen = new Map()) => {
    const v = unwrapProxy(value);
    if (v === null || typeof v !== "object" || utilTypes.isProxy(value) || isItem(value)) return { is: v };
    if (seen.has(v)) return seen.get(v);
    const copy = {};
    seen.set(v, copy);
    const within = (list) => list.map((x) => copyOf(x, seen));
    if (isDateValue(v)) copy.date = v.getTime();
    else if (Array.isArray(v)) copy.list = within(v);
    else if (utilTypes.isMap(v)) copy.map = within([...v].flat());
    else if (isPlainObject11ty(v)) copy.object = within(Object.entries(v).flat());
    else copy.is = v;
    return copy;
  };
  const copyOfResult = (value) => {
    const { lists, getters } = listsIn(value);
    return getters ? leavingNoTrace(() => copyOf(value), lists.keys()).gave : copyOf(value);
  };
  const sameCopy = (a, b, met = new Map()) => {
    if (met.get(a) === b) return true;
    met.set(a, b);
    return ["is", "date"].every((k) => Object.is(a[k], b[k]) && k in a === k in b) &&
      ["list", "map", "object"].every((k) =>
        a[k] === undefined || b[k] === undefined ? a[k] === b[k] : a[k].length === b[k].length && a[k].every((x, i) => sameCopy(x, b[k][i], met)));
  };
  // Whether each of `paths` in the `data` of each of `items` is plain values all the way: no
  // getter, and nothing else that runs code when it is read.
  const heldIn = (items) => (paths) =>
    !paths.flat().some((key) => getterKeys.has(key)) &&
    items.every((item) => {
      const data = ownDescriptor(unwrapProxy(item), "data");
      return data !== undefined && "value" in data && paths.every((path) => {
        let o = unwrapProxy(data.value);
        for (const key of path) {
          if (o === undefined || o === null) return true;
          if (typeof o === "function" || isPatched(key)) return false;
          if (typeof o !== "object") return true;
          if (utilTypes.isProxy(o)) return false;
          const d = ownDescriptor(o, key);
          if (d === undefined) return Array.isArray(o) || isPlainObject11ty(o);
          if (!("value" in d)) return false;
          o = unwrapProxy(d.value);
        }
        return true;
      });
    });
  // `api.getAll().reduce((map, page) => { map[page.url] = page; return map; })`: with no initial
  // value the first page is the map, with the others set on it by url. Which page is first Brrrty
  // may not know, and it can't follow a page set on a page, so this callback isn't run: Brrrty
  // makes the map itself (see `map_by_url`).
  const REDUCES_BY_URL = (() => {
    const name = String.raw`([A-Za-z_$][\w$]*)`;
    const reducer = String.raw`(?:function\s*)?\(\s*${name}\s*,\s*(?!\3\b)${name}\s*,?\s*\)\s*(?:=>\s*)?\{\s*\3\s*\[\s*\4\s*\.\s*url\s*\]\s*=\s*\4\s*;?\s*return\s+\3\s*;?\s*\}`;
    const call = String.raw`\s*\.\s*getAll\s*\(\s*\)\s*\.\s*reduce\s*\(\s*`;
    const end = String.raw`\s*,?\s*\)`;
    const body = (api) => String.raw`${api}${call}${reducer}${end}`;
    // The reducer's names are groups 3 and 4 in both.
    return [
      new RegExp(String.raw`^(?:\(\s*${name}\s*\)|${name})\s*=>\s*(?:\{\s*return\s+)?${body(String.raw`(?:\1|\2)`)}\s*;?\s*\}?$`),
      new RegExp(String.raw`^function(?:\s+${name})?\s*\(\s*${name}\s*\)\s*\{\s*return\s+${body(String.raw`\2`)}\s*;?\s*\}$`),
    ];
  })();
  const reducesByUrl = (fn) => {
    const source = String(fn).replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, " ").trim();
    return REDUCES_BY_URL.some((shape) => shape.test(source));
  };
  // More lists than this from one callback, and the pages that read it would be tried too often.
  const MAX_LISTS = 128;
  // 11ty's `getCollections()` returns the object of collections added so far, keyed by name.
  const collectionsAdded = {};
  methods.getCollections = () => collectionsAdded;
  methods.addCollection = (name, fn) => {
    if (typeof fn !== "function") {
      throw new Error(`Unable to add collection "${name}": the callback must be a function (\`addCollection\`)`);
    }
    name = namespaced(name);
    if (collectionNames.has(name)) {
      throw new Error(`config.addCollection(${name}) already exists. Try a different name for your collection.`);
    }
    collectionNames.add(name);
    collectionsAdded[name] = fn;
    // Notes what the collection returned, to see a later callback change a list in it.
    const record = (value) => {
      resultsRecorded++;
      returned.set(String(name), { value, ...listsIn(value), last: new Map(), sorted: false, before: undefined, dropped: false });
    };
    // Notes a list the callback is given.
    const giving = (list) => {
      const given = listsGiven.get(String(name));
      if ((given.entries += list.length) <= MAX_GIVEN) given.lists.push(list);
      return list;
    };
    const byUrl = reducesByUrl(fn);
    const once = function (items, sorted, tags, unordered, byDate, tiedDates, trial, undatedPaths = [], undatedTags = [], [lostDates, datesWhy] = [[], ""], [lostTags, tagsWhy] = [[], ""]) {
      // A call made only for what it writes, in a build that is thrown away (see `StoppedCallbacks`
      // in Brrrty): the callback was stopped where it asked for a list Brrrty can't give, and 11ty
      // runs all of it. It is given the list as it stands, so that what it writes is known (see
      // `noteLost`), and fails at its end, so nothing of it is taken.
      const forWrites = trial === "writes";
      if (byUrl && items.length > 0 && !isPatched("reduce")) return { "brrrty:by-url": true };
      // The refusal of a call whose answer Brrrty can't give: it is the callback's result even when
      // the callback catches it, or throws another error for it.
      let orderAsked = null;
      const refuseOrder = (why) => {
        if (forWrites) return;
        orderAsked ??= new Error(why);
        throw orderAsked;
      };
      // A page Brrrty can't place (it has no date it can read, or its template makes one per name in
      // `collections`) that a call would return makes its result unknowable: the error carries the
      // page's number among them back to Brrrty, which refuses only what reads this.
      const checkUndated = (keep, keepItem = () => true) => {
        const i = undatedPaths.findIndex((p, k) => keep(undatedTags[k]) && keepItem({ inputPath: p }));
        if (i >= 0) refuseOrder(`brrrty-undated:${i}`);
      };
      // A failed callback changed these pages' `date` or `data.tags`, which 11ty sorts and filters
      // the live items by; Brrrty has the old ones.
      const datesMoved = Array.from(lostDates);
      const byChangedDate = (order) => {
        if (order.length > 1 && order.some((i) => datesMoved.includes(i))) refuseOrder(datesWhy);
      };
      const byChangedTags = (tags) => {
        if (tags && lostTags.length) refuseOrder(tagsWhy);
      };
      const pick = (isSorted, keep, keepItem = () => true) => {
        checkUndated(keep, keepItem);
        if (!isSorted && unordered && !trial) refuseOrder(`getAll() gives pages in the order 11ty added them, ${unordered}`);
        const order = isSorted ? sorted : items.map((_, i) => i);
        const picked = order.filter((i) => keep(tags[i]) && keepItem(items[i]));
        if (isSorted) byChangedDate(picked);
        return giving(picked.map((i) => items[i]));
      };
      const api = {
        getAll: () => pick(false, () => true),
        getAllSorted: () => pick(true, () => true),
        getFilteredByTag: (tag) => {
          byChangedTags(!!tag);
          return pick(true, (have) => !tag || have.includes(tag));
        },
        getFilteredByTags: (...want) => {
          byChangedTags(want.length > 0);
          return pick(true, (have) => want.every((t) => have.includes(t)));
        },
        getFilteredByGlob: (globs) => {
          const list = (Array.isArray(globs) ? globs : [globs]).map((g) => {
            if (typeof g !== "string") throw new Error(`getFilteredByGlob takes a glob or an array of globs, not a ${g === null ? "null" : typeof g}`);
            return compileGlob(g);
          });
          const picked = pick(true, () => true, (item) => list.some((g) => g(item.inputPath)));
          globLists.add(picked);
          return picked;
        },
        getFilteredByGlobs: () => {
          throw new Error("getFilteredByGlobs is not supported by Brrrty yet in a JavaScript config's addCollection");
        },
        getSortedByDate: () => {
          checkUndated(() => true);
          if (unordered && tiedDates) refuseOrder(`getSortedByDate() keeps pages with the same date in the order 11ty added them, ${unordered}`);
          byChangedDate(byDate);
          return giving(byDate.map((i) => items[i]));
        },
      };
      if (process.env.BRRRTY_JS_TRACE) {
        const first = (list) => list.slice(0, 10).map((i) => items[i]?.inputPath).join(" ");
        process.stderr.write(`note: collection ${name} items: ${items.length}${trial ? " (trial)" : ""}, added order: ${first(items.map((_, i) => i))}\n`);
        process.stderr.write(`note: collection ${name} sorted: ${first(sorted)}\n`);
        process.stderr.write(`note: collection ${name} by date: ${first(byDate)}\n`);
      }
      listsGiven.set(String(name), { lists: [], entries: 0 });
      const follower = writeFollower(items, trial);
      // Whether a call for writes got to the end of the callback by itself.
      let ended = false;
      const failed = (e) => {
        itemWrites = null;
        // Where it didn't, or it lacked pages, what it wrote isn't all 11ty's writes: the keys its
        // source sets count as written too.
        if (forWrites) {
          S().lost.learns = true;
          if (!ended || undatedPaths.length || datesMoved.length || lostTags.length) noteAssigned(fn, items);
          else if (S().refusedInCall === null) S().lost.ended = true;
        }
        // What it wrote is on the worker's items, and Brrrty won't take it: they are sent again.
        if (follower.any()) noteWrite();
        throw orderAsked ?? e;
      };
      let result;
      // A trial is a call 11ty doesn't make, over items it does share with the calls it makes: one
      // that writes onto an item is refused. It runs on, so that all it writes is known (see
      // `noteLost`), and the items are sent again.
      itemWrites = !trial ? follower : {
        follows(target, key) {
          const what = follower.names(target, key);
          if (what === null) return false;
          orderAsked ??= new Error(`it writes \`${what}\` onto the pages it is given, and getAll() gives those in the order 11ty added them, ${unordered}. Take them from getFilteredByGlob() or getSortedByDate() instead, which give them by date`);
          return true;
        },
      };
      try {
        result = fn(api);
      } catch (e) {
        failed(e);
      }
      const check = (value) => {
        if (forWrites) {
          ended = true;
          failed(new Error("this call was made only for what it writes"));
        }
        if (orderAsked) failed(orderAsked);
        // As 11ty's did, so what is noted is all it wrote.
        if (!trial && S().refusedInCall === null) S().lost.ended = true;
        itemWrites = null;
        let writes;
        try {
          writes = follower.done();
        } catch (e) {
          noteWrite();
          failed(e);
        }
        if (trial && writes.length) throw new Error("this callback changes a value an earlier one wrote onto a page, and its result may follow the order 11ty added the pages in");
        const sorted = followed(String(name), trial);
        // Only the last order's result of a trial is kept, so `inEveryOrder` records that one.
        if (!trial) record(value);
        return sorted.length || writes.length ? { "brrrty:result": value, "brrrty:sorted": sorted, "brrrty:writes": writes } : value;
      };
      return result && typeof result.then === "function" ? result.then(check, failed) : check(result);
    };
    // With `orders` (each the index of every item, in another order they could have been added
    // in, or of those there may be by then), the callback is tried in each, and its result is given only when all agree: then it
    // doesn't depend on the order. Trying them here takes one request however many there are.
    // When they don't agree, and the callback does nothing but list pages, Brrrty gets every list:
    // the pages that read the collection are then tried with each. `lists` holds the different
    // ones, as indexes into `items`, and `byOrder` which one each order gives, the usual one first
    // (nothing when there are too many).
    const inEveryOrder = async (orders, items, sorted, tags, unordered, byDate, ...rest) => {
      // What the trial costs beyond the callback's own work, for the trace: each read of the item
      // list goes through Brrrty's view of it, so it should be read once, not once per order.
      const trace = process.env.BRRRTY_JS_TRACE;
      let reads = 0;
      const recordedBefore = resultsRecorded;
      if (trace) {
        items = new Proxy(items, {
          get(list, key) {
            if (typeof key === "string" && /^\d/.test(key)) reads++;
            return list[key];
          },
        });
      }
      // Brrrty's lists are views that make every read dear, so each is read once, not per order.
      [items, sorted, tags, byDate] = [items, sorted, tags, byDate].map((list) => Array.from(list));
      const inOrder = (order) => {
        const place = [];
        order.forEach((was, now) => (place[was] = now));
        const moved = (list) => list.map((i) => place[i]).filter((i) => i !== undefined);
        const at = (list) => order.map((i) => list[i]);
        const [tiedDates, trial, undatedPaths, undatedTags, [dates, datesWhy], lostTags] = rest;
        const call = () => once(at(items), moved(sorted), at(tags), unordered, moved(byDate), tiedDates, trial, undatedPaths, undatedTags, [moved(Array.from(dates)), datesWhy], lostTags);
        if (sorts === null) return call();
        const { result, settled } = watchSort(sorts, call);
        if (!settled) sorts = null;
        return result;
      };
      // A callback whose sort leaves one order (`sortsAll`) gives one result from all of them, if
      // what it calls answers alike each time. The pages the other way round are tried still, to
      // see that it does: not one of `orders`, whose first may be the usual one again.
      // A sort says nothing of a result with fewer items.
      let sorts = orders.length > 1 && orders.every((o) => o.length === items.length) ? sortsAll(fn) : null;
      const usual = items.map((_, i) => i);
      const firstResult = await inOrder(usual);
      const first = copyOfResult(firstResult);
      // The usual order again at the end: its result is the one that is kept.
      let result;
      let tried = 1;
      if (sorts !== null) {
        tried++;
        try {
          if (!sameCopy(first, copyOfResult(await inOrder([...usual].reverse())))) sorts = null;
        } catch {
          sorts = null;
        }
      }
      // 11ty may never add the pages the other way round, so what that gives decides nothing but
      // this: unless it is the same, every order is tried after all.
      const left = [...(sorts === null ? orders : []), usual];
      while (left.length > 0) {
        const settled = sorts !== null;
        result = await inOrder(left.shift());
        tried++;
        // Its sort left pages tied only this time.
        if (settled && sorts === null) left.push(...orders, usual);
        if (sameCopy(first, copyOfResult(result))) continue;
        // Both orders ran to the end with no write or shared sort (`once` throws at those). When
        // the callback also only lists pages, its result is all that follows the order: only a
        // page that reads the collection can show it.
        // (Not with some of the pages: no page could be tried with every list.)
        const keeps = rest[1] !== "some" && onlyListsPages(fn, heldIn(items));
        if (!keeps) throw new Error(FOLLOWS);
        const at = new Map(items.map((item, i) => [item, i]));
        const lists = [];
        const byOrder = [];
        const known = new Map();
        const add = (list) => {
          const places = list.map((item) => at.get(item));
          const key = places.join();
          if (!known.has(key)) known.set(key, lists.push(places) - 1);
          byOrder.push(known.get(key));
        };
        add(firstResult);
        for (const o of orders) {
          add(await inOrder(o));
          if (lists.length <= MAX_LISTS) continue;
          // The usual list says which pages there are in all of them.
          if (keeps === "all") return { "brrrty:lists": lists.slice(0, 1), "brrrty:by-order": [], "brrrty:keeps": keeps };
          throw new Error("brrrty-only-the-result");
        }
        return { "brrrty:lists": lists, "brrrty:by-order": byOrder, "brrrty:keeps": keeps };
      }
      record(result);
      if (trace) {
        process.stderr.write(`note: collection ${name} tried in ${tried} orders: ${items.length} items, ${reads} item reads, ${resultsRecorded - recordedBefore} results recorded\n`);
      }
      return result;
    };
    // 11ty makes one call, so what the trials leave in the config's variables must reach no later
    // one. A replay tries that: it makes one more call before the trials and one after, each with
    // the pages the other way round. A later call that reads what they left (a memo, a counter)
    // then gives something else than in the build, which refuses it. What these calls give or
    // throw is dropped, with all they would otherwise add to the reply.
    const shake = async ([items, sorted, tags, unordered, byDate, tiedDates, trial, undatedPaths, undatedTags, [dates, datesWhy], lostTags]) => {
      const st = S();
      const { lost, refusedInCall, clockFeed } = st;
      st.lost = { ...lost, log: [], changedLists: [] };
      // The clock and random values the build read are for the calls it made.
      if (clockFeed !== null) st.clockFeed = { ...clockFeed };
      const last = items.length - 1;
      const turned = (list) => Array.from(list, (i) => last - i);
      const reversed = (list) => Array.from(list).reverse();
      try {
        await once(reversed(items), turned(sorted), reversed(tags), unordered, turned(byDate), tiedDates, trial, undatedPaths, undatedTags, [turned(dates), datesWhy], lostTags);
      } catch {
        // The trials say what is wrong with the callback.
      } finally {
        Object.assign(st, { lost, refusedInCall, clockFeed });
      }
    };
    const run = (orders, ...input) => {
      // Tried with other pages than 11ty's one call has (`trial`): what it kept of them, no replay could
      // tell from what 11ty's keeps. A replay takes the build's word, as other code may have crossed by now.
      if (orders && input[6] === "some") {
        const s = S();
        if (!REPLAY_ROLE) s.unproven = !keepsNothing(fn);
        if (s.unproven) throw new Error("Brrrty can't tell that the callback keeps nothing of the pages it is given");
      }
      S().lost = { items: input[0], log: [], ended: false, changedLists: changedSince(String(name)), heldSince: heldSince(String(name)) };
      if (!orders) return once(...input);
      if (!REPLAY_ROLE) return inEveryOrder(orders, ...input);
      return shake(input).then(async () => {
        const result = await inEveryOrder(orders, ...input);
        await shake(input);
        return result;
      });
    };
    Object.defineProperty(run, "brrrtyUserFn", { value: fn });
    Object.defineProperty(run, "brrrtyCollection", { value: String(name) });
    Object.defineProperty(run, "brrrtySending", { value: (encode) => sending(String(name), encode) });
    functions.push({ kind: "collection", name: String(name), fn: run, givesList: givesNewList(fn), mayWrite: mayWriteOntoPages(fn) });
  };
  // `addExtension(extensions, options)` (11ty 3.1.8 UserConfig): a file with the extension is a
  // template; `compile(content, inputPath)` makes its render function. The extension is
  // recorded as `{ name, output }`; an option Brrrty does not model is noted, not ignored.
  methods.addExtension = (fileExtension, options = {}) => {
    const before = [...customExtensions.keys()];
    for (const extension of Array.isArray(fileExtension) ? fileExtension : [fileExtension]) {
      if (customExtensions.has(String(extension))) {
        throw new Error(`An attempt was made to override the "${extension}" template syntax twice (via the \`addExtension\` configuration API). A maximum of one override is currently supported.`);
      }
      const entry = Object.assign({ key: extension, extension }, options);
      const name = String(extension).toLowerCase();
      // An alias of the JavaScript template format runs the file as `11ty.js` does (its
      // `defaultRenderer`); an alias of any other format is not modelled.
      const jsAlias = ["11ty.js", "11ty.cjs", "11ty.mjs"].includes(String(entry.key).toLowerCase());
      // 11ty lowercases a file's name but not the key, so an entry with an uppercase letter makes
      // no file a template (its format, if listed, is copied). It still comes off a name written
      // in its own case, and is an engine 11ty 2.x can be given by name, so Brrrty is told of it
      // as written. With a `key` of its own, its `compile` is that other format's.
      if (name !== String(extension)) {
        if (entry.key !== entry.extension && !(jsAlias && typeof entry.compile !== "function")) {
          notedAt("addExtension (an alias, option `key`)");
          continue;
        }
        customExtensions.set(String(extension), entry);
        (values.extensions ||= []).push({ name: String(extension), output: "html" });
        continue;
      }
      if (entry.key !== entry.extension && !jsAlias) notedAt("addExtension (an alias, option `key`)");
      // The files are this entry's, but 11ty runs the `compile` of the first entry whose key
      // is the same in lowercase, with this one's options. Keys of one call share both.
      else if (before.some((key) => key.toLowerCase() === name)) notedAt(`addExtension ("${name}", after a key that differs only in case)`);
      else if (BUILT_IN_FORMATS.has(name)) notedAt(`addExtension ("${name}", a built-in format)`);
      else if (typeof entry.compile !== "function" && !jsAlias) notedAt("addExtension (without `compile`)");
      else {
        customExtensions.set(name, entry);
        const permalink = entry.compileOptions?.permalink;
        // 11ty writes a virtual template of such an alias as it is: no front matter is read
        // (`useJavaScriptImport`), and no string of it is rendered.
        const writesVirtual = jsAlias && typeof entry.compile !== "function" && (!("useJavaScriptImport" in entry) || Boolean(entry.useJavaScriptImport)) && (!("getData" in entry) || entry.getData === false) && (permalink === undefined || permalink === "raw");
        (values.extensions ||= []).push({ name, writesVirtual, output: String(entry.outputFileExtension ?? "html"), permalink: typeof permalink === "function" ? "function" : permalink === undefined && !jsAlias ? "unset" : "asWritten", useLayouts: Boolean(entry.useLayouts ?? true), plainData: !jsAlias && (!("getData" in entry) || entry.getData === false) && (!("read" in entry) || Boolean(entry.read)) && !entry.useJavaScriptImport, readsText: !jsAlias && (!("read" in entry) || Boolean(entry.read)) && !entry.useJavaScriptImport });
        for (const [key, why] of [["read", entry.read === false], ["compileOptions.permalink", permalink !== undefined && permalink !== "raw" && typeof permalink !== "function"]]) {
          if (why) notedAt(`addExtension (option \`${key}\`)`);
        }
      }
    }
  };
  // `addDataExtension(extensions, parser)`: global data files with the extension are parsed in
  // Node. `parser` is a function or `{ parser, read, encoding }`; `read: false` hands the parser
  // the file's path instead of its contents.
  methods.addDataExtension = (extensions, parser) => {
    const options = typeof parser === "function" ? { parser } : parser;
    if (typeof options?.parser !== "function") return notedAt("addDataExtension (without a parser function)");
    for (const raw of String(extensions).split(",")) {
      const name = raw.trim();
      if (!name) continue;
      if (["json", "js", "cjs", "mjs", "rhai"].includes(name)) {
        notedAt(`addDataExtension ("${name}", a built-in format)`);
        continue;
      }
      if (!dataExtensions.has(name)) (values.dataExtensions ||= []).push(name);
      // As 11ty's `UserConfig.addDataExtension`: `read` only when absent or `=== true`; the
      // encoding is the given one when truthy or `null`, else utf8.
      const read = !("read" in options) || options.read === true;
      const encoding = options.encoding || options.encoding === null ? options.encoding : "utf8";
      dataExtensions.set(name, { parser: options.parser, read, encoding });
    }
  };
  // `setFrontMatterParsingOptions`: gray-matter's `engines.yaml`, `delimiters` and excerpt
  // options. A YAML engine is the config's `parse` (a function or `{ parse }`), run in Node. Any
  // other option stays recorded as unsupported, naming it. 11ty 3 merges each call into its own
  // defaults with `DeepCopy`; 1.x and 2.x replace the options.
  const unsupportedEngine = (name) => () => {
    throw new Error(`Brrrty does not run the front matter \`${name}\` engine`);
  };
  const defaultEngines = Object.fromEntries(["yaml", "javascript", "jsLegacy", "node"].map((name) => [name, unsupportedEngine(name)]));
  let frontMatterCalls = { engines: { ...defaultEngines } };
  let frontMatterRefused = [];
  methods.setFrontMatterParsingOptions = (given = {}) => {
    const options = writeWrapper.major() < 3 ? { ...given } : deepCopy(frontMatterCalls, given);
    frontMatterCalls = options;
    const refused = [];
    const refuse = (name, how = "") => refused.push(`setFrontMatterParsingOptions (option \`${name}\`${how})`);
    const engines = options.engines || {};
    const ownEngines = Object.keys(engines).filter((k) => engines[k] !== defaultEngines[k] || !(k in defaultEngines));
    const yaml = ownEngines.includes("yaml") ? engines.yaml : undefined;
    const parse = typeof yaml === "function" ? yaml : yaml?.parse;
    frontMatterYaml = null;
    frontMatterOptions = {};
    delete values.frontMatterYaml;
    delete values.frontMatterDelimiters;
    delete values.frontMatterExcerpt;
    // gray-matter: `[].concat(opts.delims || opts.delimiters || "---")`, one delimiter doing for
    // both fences and any after the second unread. Strings only.
    const fence = options.delims || options.delimiters;
    let open = null;
    if (fence !== undefined && fence !== null && fence !== "" && !(Array.isArray(fence) && fence.length === 0)) {
      const list = [].concat(fence).slice(0, 2);
      if (!list.every((d) => typeof d === "string" && d !== "")) {
        refuse("delimiters");
      } else if (list.length === 1 || list[0] !== "---" || list[1] !== "---") {
        if (typeof parse === "function") {
          refuse("delimiters");
        } else {
          open = list[0];
          values.frontMatterDelimiters = [list[0], list[1] ?? list[0]];
        }
      }
    }
    // 11ty: `if (options.excerpt && fm.excerpt)`; without `excerpt`, the other two do nothing.
    const { excerpt, excerpt_separator: separator, excerpt_alias: alias } = options;
    if (excerpt) {
      const before = refused.length;
      if (typeof excerpt === "function") refuse("excerpt", " as a function");
      if (separator && typeof separator !== "string") refuse("excerpt_separator");
      if (alias && typeof alias !== "string") refuse("excerpt_alias");
      if (refused.length === before) {
        values.frontMatterExcerpt = {
          separator: separator || null,
          alias: alias || null,
          // A string `excerpt` is what gray-matter splits at, whatever else is set.
          delimiter: typeof excerpt === "string" ? excerpt : null,
          open,
        };
      }
    }
    const known = ["engines", "delims", "delimiters", "excerpt", "excerpt_separator", "excerpt_alias"];
    for (const k of Object.keys(options)) if (!known.includes(k)) refuse(k);
    for (const k of ownEngines) if (k !== "yaml" || typeof parse !== "function") refuse(`engines.${k}`);
    if (typeof parse === "function") {
      // gray-matter wraps a function engine as `{ parse: fn }` and calls `engine.parse(str, opts)`.
      frontMatterYaml = typeof yaml === "function" ? { parse: yaml } : yaml;
      const opts = { ...options };
      opts.delimiters = [].concat(opts.delims || opts.delimiters || "---");
      if (opts.delimiters.length === 1) opts.delimiters.push(opts.delimiters[0]);
      opts.language = String(opts.language || opts.lang || "yaml").toLowerCase();
      // Two layers, as upstream. 11ty's defaults `{ yaml, javascript, jsLegacy, node }` take the
      // config's engines in place (`DeepCopy`); gray-matter's `defaults()` then assigns
      // `{ yaml, json, javascript }`, `opts.parsers` and that object, in that order.
      const grayMatterDefaults = {
        yaml: frontMatterYaml,
        json: {
          parse: globalThis.JSON.parse.bind(globalThis.JSON),
          stringify(obj, o) {
            o = Object.assign({ replacer: null, space: 2 }, o);
            return globalThis.JSON.stringify(obj, o.replacer, o.space);
          },
        },
        javascript: { parse: unsupportedEngine("javascript") },
      };
      opts.engines = Object.assign({}, grayMatterDefaults, opts.parsers, defaultEngines, engines);
      frontMatterOptions = opts;
      values.frontMatterYaml = true;
    }
    // The options so far are checked whole each time, so this call's refusals replace the last
    // one's; an option refused before keeps the place of the call that set it.
    const earlier = frontMatterRefused;
    for (const entry of earlier) unsupported.splice(unsupported.indexOf(entry), 1);
    frontMatterRefused = refused.map((method) => earlier.find((e) => e.method === method) || { method, at: configPlace() });
    unsupported.push(...frontMatterRefused);
  };
  // `setLiquidOptions`: Brrrty's Liquid already runs with 11ty's defaults (dynamicPartials and
  // strictFilters on), so those two set to `true` change nothing. `timezoneOffset` as a number
  // is the date filters' default zone. `cache` as a boolean only memoises parses, so it is a
  // no-op. Any other option, or either set otherwise, stays
  // recorded as unsupported, naming the option.
  methods.setLiquidOptions = (options) => {
    for (const [k, v] of Object.entries(options || {})) {
      if ((k === "dynamicPartials" || k === "strictFilters") && v === true) continue;
      // LiquidJS's `cache` only memoises parsed templates; output is the same either way.
      if (k === "cache" && typeof v === "boolean") continue;
      if (k === "timezoneOffset" && typeof v === "number" && Number.isFinite(v)) {
        values.liquidTimezoneOffset = v;
        continue;
      }
      notedAt(`setLiquidOptions (option \`${k}\`)`);
    }
  };
  // `setNunjucksEnvironmentOptions`: 11ty builds `new Environment(loader, { dev: true, ...options })`,
  // and a later call replaces an earlier one. `trimBlocks`, `lstripBlocks` and `autoescape` as
  // booleans are read in Rust; `dev: true` is what 11ty already sets. Any other option stays
  // recorded as unsupported, naming the option.
  methods.setNunjucksEnvironmentOptions = (options) => {
    delete values.nunjucksTrimBlocks;
    delete values.nunjucksLstripBlocks;
    delete values.nunjucksAutoescape;
    for (const [k, v] of Object.entries(options || {})) {
      if (k === "trimBlocks" && typeof v === "boolean") values.nunjucksTrimBlocks = v;
      else if (k === "lstripBlocks" && typeof v === "boolean") values.nunjucksLstripBlocks = v;
      else if (k === "autoescape" && typeof v === "boolean") values.nunjucksAutoescape = v;
      else if (k === "dev" && v === true) continue;
      else notedAt(`setNunjucksEnvironmentOptions (option \`${k}\`)`);
    }
  };
  // 11ty 3 deep-merges data by default, as Brrrty's cascade does: `true` changes nothing.
  // `false` (or anything else) would change the merge, so it stays recorded as unsupported.
  methods.setDataDeepMerge = (v) => {
    if (v !== true) notedAt("setDataDeepMerge");
  };
  // `setDateTimeZone(zone, { adapter })` (11ty 4): front matter date strings with no offset are
  // read in `zone`. Brrrty reads them with its own tz data (in Rust), so a custom `adapter`,
  // which only stands in for `Temporal`, is not called.
  methods.setDateTimeZone = (zone) => {
    values.dateTimeZone = zone;
  };
  // `addWatchTarget` only feeds 11ty's watcher and dev server; it never changes the files a build writes.
  methods.addWatchTarget = () => {};
  // `setServerOptions` and `setServerPassthroughCopyBehavior` only configure the dev server.
  methods.setServerOptions = () => {};
  methods.setServerPassthroughCopyBehavior = () => {};
  // `setUseGitIgnore(bool)`: read in Rust, where the ignore files are read.
  // 11ty stores `!!enabled`, so any value (or none) is valid.
  methods.setUseGitIgnore = (v) => {
    values.useGitIgnore = !!v;
  };
  // Only records what the last call got: what it means depends on the 11ty version and on the
  // returned list, which `brrrty init` may have moved to the Rhai config. `base_formats` in
  // `js_config.rs` decides.
  methods.setTemplateFormats = (formats) => {
    // 11ty 3 reads the list once the config function returns, before it runs the plugins, so a
    // queued plugin's call changes nothing. 2.x and older read it after them.
    if (!(writeWrapper.major() < 3) && pluginsStarted) return;
    if (Array.isArray(formats) || typeof formats === "string") values.templateFormats = { got: "list", list: formats };
    else values.templateFormats = { got: formats === undefined ? "undefined" : formats === null ? "null" : formats ? "other" : "falsy" };
  };
  methods.addTemplateFormats = (formats) => {
    (values.templateFormatsAdded ||= []).push(...[].concat(formats));
  };
  // `addTemplate(inputPath, content, data)`: a virtual template, built in Rust.
  methods.addTemplate = (inputPath, content, data) => {
    const made = { inputPath: String(inputPath), content: String(content), data: data ?? {} };
    virtualTemplates.push(made);
    (values.virtualTemplates ||= []).push(made);
  };
  // 11ty 3.1.8 `CodeManager.runTransforms`: each in turn, awaited, with the same `this`
  // (`page`, `type`, `buckets`), handed what the one before gave. The list is read at each call.
  // Brrrty is told when the last one gave bytes (a Buffer or a Uint8Array): the page gets their
  // string, a bundle's file the bytes. The reply is then `[string, bytes, whether it is a Buffer]`,
  // a character a byte; a list is `[list]`, and anything else is itself (read by `bundle_code` in
  // js_config.rs).
  const bundleTransforms = (list) => async function (content) {
    for (const transform of list) content = await transform.call(this, content);
    if (util.types.isUint8Array(content)) {
      const bytes = Buffer.from(content.buffer, content.byteOffset, content.byteLength);
      return [String(content), bytes.toString("latin1"), Buffer.isBuffer(content)];
    }
    return Array.isArray(content) ? [content] : content;
  };
  // 11ty's bundle plugin: four options are read (in Rust); any other is recorded as unsupported.
  // 11ty keeps the lists of bundle 3 (`eleventyConfig.addBundle`, one manager a name, the first
  // call's options) apart from bundle 1.x's (new lists at each `addPlugin`). `getBundle` and each
  // `{% name %}` tag are whichever registered last: that decides what Brrrty's one bundle a name is.
  const bundle3 = new Map();
  const bundle1 = new Map();
  // Who added the name's paired tag last, and `getBundle`: 3 until 1.x's plugin body runs, and
  // again after a bundle 3 `addPlugin` (the config's own `addBundle` doesn't add `getBundle`).
  const tagOf = new Map();
  let getBundleOf = 3;
  const bundleOptionsRead = (name, o) => {
    const { toFileDirectory: d, bundleHtmlContentFromSelector: s, outputFileExtension: e, hoist: h, delayed: dl, hoistDuplicateBundlesFor: _ignored, v1, bundleExportKey: bk, ...r } = o || {};
    // A falsy `transforms` is never set (`eleventy.bundleManagers.js` in 3.0.7). A list of
    // functions runs over the bundle's code (`bundleTransforms`); anything else is refused.
    const list = r.transforms;
    if (!list) delete r.transforms;
    else if (Array.isArray(list) && list.every((t) => typeof t === "function")) {
      delete r.transforms;
      if (list.length > 0) functions.push({ kind: "bundleTransform", name, fn: bundleTransforms(list) });
    }
    // `hoistDuplicateBundlesFor` is eleventy-plugin-webc's own option; the bundle plugin ignores it.
    for (const k in r) if (r[k] !== undefined && (typeof r[k] === "function" || r[k]?.length !== 0) && r[k] !== (k[0] == "s" ? name : "bundle")) notedAt(`addBundle (option \`${k}\`)`);
    return { d, s, e, h, dl, bk };
  };
  methods.addBundle = (name, o) => {
    name = String(name);
    const v1 = o?.v1 === true;
    // 11ty's `javascriptFunctions` gets the name's paired shortcode at every call, a name's first
    // or not, so it replaces a config function of that name added in between.
    onThis(name);
    if (v1) {
      // The native 1.x plugin body: its own lists and `getBundle`.
      bundle1.set(name, bundleOptionsRead(name, { ...o, transforms: undefined }));
      getBundleOf = 1;
    } else if (!bundle3.has(name)) {
      bundle3.set(name, bundleOptionsRead(name, o));
    }
    tagOf.set(name, v1 ? 1 : 3);
    if (!(values.bundles ||= []).includes(name)) values.bundles.push(name);
    resolveBundles();
  };
  // A function the bundle plugin puts on a JavaScript template's `this`, in its place among the
  // config's own.
  const onThis = (name) => functions.push({ kind: "bundleThis", name });
  const resolveBundles = () => {
    for (const name of values.bundles || []) {
      const three = bundle3.get(name);
      const one = bundle1.get(name);
      let read = three ?? one;
      // Bundle 3's manager exists (so 11ty prunes) but nothing prints its lists: what its
      // selector takes from a page is gone, and its `transforms` never run.
      let unread = false;
      let tagUnread = false;
      if (getBundleOf === 1 && one) {
        unread = three !== undefined;
        read = unread ? { ...one, s: three.s } : one;
        tagUnread = tagOf.get(name) === 3;
      }
      const { bk, ...options } = read;
      (values.bundleOptions ||= {})[name] = { ...options, v1: three === undefined, unread, tagUnread };
      // The template export `addExportsToBundles` reads: `bundle` unless renamed, off when
      // falsy; bundle plugin 1.x has none.
      (bundleExportKeys ||= new Map()).set(name, three === undefined ? null : three.bk === undefined ? "bundle" : three.bk || null);
    }
  };
  // 11ty's `CodeManager.addToPage`: the same lists, sent to Brrrty, which holds the bundles.
  const addToPage = (name, url, code = [], bucket) => {
    if (!Array.isArray(code) && code) code = [code];
    if (code.length === 0) return;
    const codes = code.map((entry) => entry.trim());
    // While the config loads, 11ty clears what was added before it builds (`eleventy.before`).
    if (requestContext.getStore()?.op === "configLoad") return;
    const buckets = Array.isArray(bucket) ? bucket.map(String) : typeof bucket === "string" ? bucket.split(",") : ["default"];
    askFilter(`addToPage:${name}`, [url, codes, buckets]);
  };
  // 11ty's `getBundleManagers()`: an object keyed by bundle name.
  methods.getBundleManagers = () => {
    const out = {};
    for (const name of values.bundles || []) {
      out[name] = { addToPage: (...args) => addToPage(name, ...args), setHoisted() {}, getBundleExportKey: () => bundleExportKeys?.get(name) ?? null };
    }
    return out;
  };
  // 11ty's `getFilters()`, `getShortcodes()` and `getPairedShortcodes()`: objects keyed by
  // name of the universal ones registered so far (a later registration of a name replaces an earlier one).
  // 11ty's bundle plugin adds `getBundle` and `getBundleFileUrl` as universal shortcodes and a
  // paired one per `addBundle` name, before the config runs. Brrrty runs bundles natively, so
  // the two single ones return 11ty's placeholder text, which Brrrty swaps for the bundle's code once the page
  // is rendered (the same swap 11ty does); the paired ones can't add code to the page from
  // here and refuse by name when called.
  const bundleShortcodes = (kind) => {
    const out = Object.create(null);
    if (kind === "shortcode") {
      for (const [name, tag] of [["getBundle", "get"], ["getBundleFileUrl", "file"]]) {
        out[name] = (bundle, bucket) => {
          const b = String(bundle);
          if (!(values.bundles || []).includes(b)) {
            throw new Error(`Brrrty \`${name}\` asks for the bundle \`${b}\`, which the config doesn't add (\`addBundle\`)`);
          }
          return `/*__EleventyBundle:${tag}:${b}:${bucket === undefined || bucket === null || bucket === "" ? "default" : bucket}:EleventyBundle__*/`;
        };
      }
    } else if (kind === "pairedShortcode") {
      for (const b of values.bundles || []) {
        out[b] = () => {
          throw new Error(`Brrrty doesn't support calling the \`${b}\` bundle's paired shortcode from a custom engine's template yet`);
        };
      }
    }
    return out;
  };
  // `getFilters()` also holds 11ty's own filters from the start (probed in 11ty 3.1.8: corpus
  // `probes/builtin-filters-getfilters`), so an engine that copies them (eleventy-plugin-vento)
  // has them. Each is a wrapper that finds Brrrty's own filter when called.
  const elevensFilters = () => {
    const out = Object.create(null);
    for (const name of EARLY_BUILT_INS) {
      const own = builtInWrapper(name);
      // With the I18n plugin, wherever it is added, 11ty's are locale aware, which the wrapper isn't.
      out[name] = typeof COLLECTION_ITEM_FILTERS[name] !== "number"
        ? own
        : function (...args) {
            if (values.i18n) throw refuse(`calls \`${name}\` from \`getFilters()\` with the i18n plugin, which Brrrty doesn't support yet`);
            return own.apply(this, args);
          };
    }
    return out;
  };
  methods.getFilters = () => ({ ...elevensFilters(), ...universal("filter") });
  for (const [method, kind] of [["getShortcodes", "shortcode"], ["getPairedShortcodes", "pairedShortcode"]]) {
    methods[method] = () => ({ ...bundleShortcodes(kind), ...universal(kind) });
  }
  methods.versionCheck = () => {};
  // `on(event, handler)` and `once`: the handlers of the two events a build emits around
  // writing (Eleventy.js `executeBuild`: `beforeBuild` and `eleventy.before` before, `afterBuild`
  // and `eleventy.after` after) are run by `runEvents`. Events 11ty only emits in watch and serve
  // mode never fire in a build. Any other event is recorded as unsupported, naming it.
  const handlers = new Map();
  // 11ty 3.1.8 `Eleventy.init()` emits these once, in this order, after the config loaded.
  const INIT_EVENTS = ["eleventy.config", "eleventy.extensionmap", "eleventy.directories"];
  // 1.x and 2.x also emit `eleventy.env`, after the first. Only the serverless plugin's handlers of
  // it run: a site's own are refused by name.
  const EMITTED_AT_INIT = ["eleventy.config", "eleventy.env", "eleventy.extensionmap", "eleventy.directories"];
  // What each init handler is given: 11ty's TemplateConfig (`userConfig` is the config
  // function's `eleventyConfig`), its EleventyExtensionMap, and the userspace `directories`.
  // Handlers keep these objects and read them later, while pages render. A member Brrrty
  // doesn't model throws an Error naming it, whenever it is read, never a silent `undefined`.
  // `then` (await) and `toJSON` (JSON.stringify) are protocol probes, not reads of a member:
  // absent in 11ty too, so they stay `undefined`.
  const modelled = (name, own) =>
    new Proxy(own, {
      get(t, key, recv) {
        if (typeof key === "symbol" || key === "then" || key === "toJSON" || key in t) return Reflect.get(t, key, recv);
        throw new Error(`${name}: \`${String(key)}\` is not supported by Brrrty yet`);
      },
    });
  // Follows 11ty's src/Util/ExistsCache.js (3.1.x), only the members whose result depends on the
  // filesystem alone: `exists` is `fs.existsSync` remembered per path, `isDirectory` is `exists`
  // then a remembered `statSync`, `set` stores under a `./`-prefixed key
  // (TemplatePath.addLeadingDotSlash). `has`, `size` and `lookupCount` are left out on purpose:
  // 11ty's cache is shared with its own layout and data-file lookups, so what they report
  // depends on state Brrrty doesn't have; they give `modelled()`'s named refusal.
  const existsMap = new Map();
  const dirMap = new Map();
  const existsCache = modelled("eleventy.config event argument existsCache", {
    set(p, isExist) {
      const k = p === "." || p === ".." ? `${p}/` : p.startsWith("./") || p.startsWith("../") || path.isAbsolute(p) ? p : `./${p}`;
      existsMap.set(k, Boolean(isExist));
    },
    exists(p) {
      if (!existsMap.has(p)) existsMap.set(p, Boolean(fs.existsSync(p)));
      return existsMap.get(p);
    },
    isDirectory(p) {
      if (!this.exists(p)) return false;
      if (!dirMap.has(p)) dirMap.set(p, fs.statSync(p).isDirectory());
      return dirMap.get(p);
    },
  });
  // What the handlers called that 11ty doesn't read, to say so once.
  const ignoredLate = new Set();
  const runInitEvents = async (returned, file) => {
    built = { pathPrefix: target.pathPrefix, dir: target.dir, directories: target.directories };
    merged = true;
    let templateConfig = modelled("eleventy.config event argument", {
      userConfig: proxy,
      get inputDir() { return directories.input; },
      getPathPrefix: () => resolved("pathPrefix"),
      existsCache,
    });
    // `getExtensionsFromKey(key)` (EleventyExtensionMap.js): the extensions of a template format
    // key, from 11ty's table of built-ins plus the `addExtension` entries (a key with no
    // extension gives `[]`). The `11ty.js` format has three; the others are their own key.
    const builtIns = { md: ["md"], html: ["html"], njk: ["njk"], liquid: ["liquid"], "11ty.js": ["11ty.js", "11ty.cjs", "11ty.mjs"] };
    let extensionMap = modelled("eleventy.extensionmap event argument", {
      getExtensionsFromKey: (key) => {
        const k = String(key);
        if (Object.hasOwn(builtIns, k)) return [...builtIns[k]];
        const custom = [...customExtensions.values()].filter((e) => e.key === k).map((e) => String(e.extension));
        return custom;
      },
      // `path` without the first extension it ends with, in 11ty's order: 1.x and 2.x have more
      // built-in ones.
      removeTemplateExtension: (path) => {
        const own = eleventyMajor() < 3 ? ["ejs", "md", "html", "hbs", "mustache", "haml", "pug", "njk", "liquid", "11ty.js", "11ty.cjs"] : Object.values(builtIns).flat();
        for (const extension of [...own, ...[...customExtensions.values()].map((e) => String(e.extension))]) {
          if (path === extension || path.endsWith(`.${extension}`)) return path.slice(0, Math.max(0, path.length - 1 - extension.length));
        }
        return path;
      },
    });
    // Handlers may give these two to 11ty's own classes (`RenderPlugin.File(path, { templateConfig,
    // extensionMap })`), which only take real ones. A site that hasn't loaded 11ty has none of its
    // classes to give them to.
    if ((handlers.has("eleventy.config") || handlers.has("eleventy.extensionmap")) && eleventyLoaded()) {
      const real = await realConfig({
        calls,
        returned,
        dirs: Object.fromEntries(["input", "output", "data", "includes", "layouts"].map((key) => [key, dirValue(key)])),
        pathPrefix: resolved("pathPrefix"),
        logger,
        // The site's own library, as Brrrty sets it up for the pages: 11ty amends a library once.
        markdown: markdownLibrary === undefined ? null : () => runMarkdown().library(),
        ownNunjucks: njkEnvironment !== undefined,
      });
      if (real.why !== undefined) {
        templateConfig = withoutReal(templateConfig, "eleventy.config event argument", real.why);
        extensionMap = withoutReal(extensionMap, "eleventy.extensionmap event argument", real.why);
      } else {
        // What the config reads and sets there stays Brrrty's; 11ty's classes read the rest.
        const userConfig = new Proxy(real.templateConfig.userConfig, {
          get: (t, key) => {
            if (modelsKey(key)) return proxy[key];
            const v = Reflect.get(t, key, t);
            return typeof v === "function" && key !== "constructor" ? v.bind(t) : v;
          },
        });
        templateConfig = realStandIn(real.templateConfig, "eleventy.config event argument", { userConfig, existsCache });
        extensionMap = realStandIn(real.extensionMap, "eleventy.extensionmap event argument", {});
      }
    }
    makeDoctorFolders();
    const env = { source: process.env.ELEVENTY_SOURCE, runMode: process.env.ELEVENTY_RUN_MODE, config: file, root: path.dirname(file), isServerless: false };
    const args = { "eleventy.config": templateConfig, "eleventy.env": env, "eleventy.extensionmap": extensionMap, "eleventy.directories": modelled("eleventy.directories event argument", directories) };
    for (const event of EMITTED_AT_INIT) {
      // 11ty emits the last one without awaiting it.
      const step = event === "eleventy.directories" ? writeWrapper.unawaited : writeWrapper.awaited;
      eventNow = event;
      for (const fn of handlers.get(event) || []) await step(() => fn.call(proxy, args[event]));
      handlers.delete(event);
    }
    eventNow = null;
    if (ignoredLate.size > 0 && !REPLAY_ROLE) {
      const calls = [...ignoredLate].map((key) => `\`${key}\``).join(", ");
      process.stderr.write(`warning: ${calls} called in an \`eleventy.config\`, \`eleventy.extensionmap\` or \`eleventy.directories\` handler does nothing: 11ty has made its config by then, so Brrrty ignores it too. Call it in the config function or a plugin.\n`);
    }
  };
  const contentMapHandlers = [];
  const NEVER_IN_A_BUILD = new Set(["beforeWatch", "eleventy.beforeWatch", "eleventy.reset", "eleventy.afterwatch", "eleventy#templateModified"]);
  const onEvent = (event, fn) => {
    if (typeof fn !== "function") return notedAt("on");
    if (INIT_EVENTS.includes(event) || (serverless && event === "eleventy.env")) {
      // Emitted once by `runInitEvents`, right after the config loads.
      if (!handlers.has(event)) handlers.set(event, []);
      handlers.get(event).push(fn);
    } else if (event === "beforeBuild" || event === "eleventy.before" || event === "afterBuild" || event === "eleventy.after") {
      // `serve` writes into a staging folder of its own and serves from it, not from the output
      // folder the handlers are told: refused by name until the two are one.
      if (process.env.ELEVENTY_RUN_MODE === "serve") return notedAt(`on(${event}) in serve`), proxy;
      if (event === "beforeBuild" || event === "eleventy.before") hasBeforeWork(`the config's \`${event}\` handler`);
      if (!handlers.has(event)) handlers.set(event, []);
      handlers.get(event).push(fn);
      if (event === "afterBuild" || event === "eleventy.after") afterHandlers.push({ event, fn });
      if (surveySafe && event === "eleventy.before") {
        if (!handlers.has("beforeSurvey")) handlers.set("beforeSurvey", []);
        handlers.get("beforeSurvey").push(fn);
      }
    } else if (event === "eleventy.contentMap" && eleventyMajor() !== 1) {
      // Brrrty makes the maps only for a config that has a handler, which it is told with the rest.
      if (sent) throw new Error("an `eleventy.contentMap` handler added after the config has loaded is not supported by Brrrty yet: add it in the config function or a plugin");
      contentMapHandlers.push(fn);
    } else if (!NEVER_IN_A_BUILD.has(event) && !(serverless && SERVERLESS_SKIPPED.has(event))) {
      notedAt(`on(${String(event)})`);
    }
    return proxy;
  };
  methods.on = onEvent;
  methods.once = onEvent;
  // --- A plugin that wraps `Eleventy.prototype.write` (`eleventy-plugin-tailwindcss` 0.3). ---
  //
  // Brrrty never calls 11ty's `write`, so `runEvents` calls the wrapper itself.
  const writeWrapper = eleventyWriteWrapper();
  let wrappedWrite;
  const findWrappedWrite = async (returned) => {
    const found = await writeWrapper.find(returned, directories.data);
    if (!found) return;
    if (found.refused) return notedAt(found.refused);
    if (process.env.ELEVENTY_RUN_MODE === "serve") return notedAt("a plugin that wraps Eleventy's `write`, in serve");
    wrappedWrite = found.write;
    hasBeforeWork("a plugin's wrapper of Eleventy's `write`");
  };
  // The wrapper's call to 11ty's own `write` lands in the stand-in's `executeBuild`, whose promise
  // is held until the pages are written: `startWrappedWrite` returns once the build may start, and
  // `finishWrappedWrite` once the wrapper has done what it does after it.
  let buildDone;
  let wrapperDone;
  const startWrappedWrite = async () => {
    // 11ty 3 has the normalized `./x/` folders; 1.x and 2.x keep them as written.
    const normalized = writeWrapper.major() >= 3;
    const started = new Promise((resolve, reject) => {
      const self = modelled("the Eleventy instance a plugin's `write` wrapper reads", {
        inputDir: normalized ? directories.input : (dirValue("input") ?? "."),
        outputDir: normalized ? directories.output : (dirValue("output") ?? "_site"),
        isDryRun: false,
        executeBuild: async () => {
          if (buildDone) throw new Error("a plugin's `write` wrapper builds more than once, which is not supported by Brrrty yet");
          const done = new Promise((built) => (buildDone = built));
          resolve();
          return done;
        },
      });
      wrapperDone = (async () => wrappedWrite.call(self))();
      wrapperDone.then(() => reject(new Error("a plugin's `write` wrapper returned without calling 11ty's own `write`, which is not supported by Brrrty yet")), reject);
    });
    await started;
  };
  const finishWrappedWrite = async () => {
    // Brrrty doesn't have 11ty's result (its copy results and templates), so reading it is refused.
    // `then` is `await` asking whether it is a promise.
    const refused = (_t, key) => {
      if (key === "then") return;
      throw new Error(`the result of Eleventy's \`write\`: \`${String(key)}\` is not supported by Brrrty yet`);
    };
    buildDone(new Proxy([], { get: refused, has: refused, getOwnPropertyDescriptor: refused, ownKeys: (t) => refused(t, "its keys") }));
    await wrapperDone;
  };
  // The `results` of the after events. Brrrty names each page's file rather than send its text, which
  // is read here before any handler runs, as one may change the file. Like 11ty's, they are plain
  // objects that a handler may sort or change: nothing is rendered after them.
  const pagesWritten = (sent) =>
    unwrapProxy(sent).map((page) => {
      const { file, ...result } = unwrapProxy(page);
      if (file === undefined) return result;
      let content = "";
      try {
        content = readFileRaw(file, "utf8");
      } catch {
        // Gone already: a tool the site started removed it.
      }
      return { ...result, content };
    });
  // A throwing handler stops the build: report which event, what and where.
  const handlerThrew = (event, e) => {
    const frame = String(e?.stack || "").split("\n").slice(1).find((l) => !l.includes("node:") && !l.includes("node_modules") && !l.includes("brrrty-worker-source"));
    const at = frame?.match(/([^\s()]+:\d+:\d+)\)?\s*$/)?.[1]?.replace(/^file:\/\//, "");
    const shown = at && at.startsWith(process.cwd() + "/") ? at.slice(process.cwd().length + 1) : at;
    return { failed: { event, error: e instanceof Error ? `${e.name}: ${e.message}` : String(e), at: shown ?? "" } };
  };
  // `eleventy.contentMap`, as TemplateMap.js emits it: all handlers get the same two objects, plain
  // ones that they may keep and change. `templates` has every template in 11ty's order, each
  // `[inputPath, [[url, groupNumber], ...]]`. Where that order changes from build to build, `other`
  // is another it may be, by index: the order check's replays give the handlers that one, so what
  // follows the order is found.
  const runContentMap = async (templates, other) => {
    let list = unwrapProxy(templates).map(unwrapProxy);
    if (REPLAY_ROLE && other !== undefined) list = unwrapProxy(other).map((i) => list[i]);
    const inputPathToUrl = {};
    const urlToInputPath = {};
    for (const [inputPath, sent] of list) {
      const pages = unwrapProxy(sent).map(unwrapProxy);
      inputPathToUrl[inputPath] = pages.map(([url]) => url);
      for (const [url, groupNumber] of pages) urlToInputPath[url] = eleventyMajor() < 3 ? inputPath : { inputPath, groupNumber };
    }
    const arg = { inputPathToUrl, urlToInputPath };
    // Brrrty has what the config gave as it was then, and 11ty's pages show it as the handlers leave it.
    const changed = heldByPages === null ? null : watchesGiven(heldByPages);
    heldByPages = null;
    try {
      await Promise.all(contentMapHandlers.map((fn) => fn.call(proxy, arg)));
    } catch (e) {
      return handlerThrew("eleventy.contentMap", e);
    }
    const stale = changed === null ? new Set() : changed();
    if (stale.size > 0) {
      return { refused: `${describeFn(runContentMap)} changes ${whatHolds(stale)}: 11ty's pages show the change, which Brrrty can't follow. Keep what the handler makes in a variable of the config's own, and read it in a filter or shortcode` };
    }
    return {};
  };
  described.set(runContentMap, () => {
    const places = contentMapHandlers.map((fn) => placeText(fn).slice(2, -1)).filter(Boolean);
    const at = places.length ? ` (${places.join(", ")})` : "";
    return contentMapHandlers.length === 1 ? `the \`eleventy.contentMap\` handler${at}` : `one of the \`eleventy.contentMap\` handlers${at}`;
  });
  // Where the config gave one of the objects `stale`, for a message.
  const whatHolds = (stale) => {
    for (const [name, value] of Object.entries(values.globalData || {})) if (reachesAny(value, stale)) return `the global data \`${name}\``;
    for (const [name, { value }] of returned) if (reachesAny(value, stale)) return `what the collection \`${name}\` returned`;
    const key = computedHolding(stale);
    return key === undefined ? "a list or object that the config gave the pages before" : `what the function of the computed data \`${key}\` returned`;
  };
  // One side of a plugin's `write` wrapper, if there is one: what to report where it failed, or null.
  const writeStep = async (side) => {
    // The replay check repeats the build's calls to compare replies. The wrapper's has none, and
    // running it again would only redo the plugin's work (Tailwind, for seconds).
    if (!wrappedWrite || REPLAY_ROLE) return null;
    // The replays don't run it, so what it looks for isn't theirs to miss.
    fileMisses.paused = true;
    try {
      await side();
      return null;
    } catch (e) {
      return handlerThrew("Eleventy.write", e);
    } finally {
      fileMisses.paused = false;
    }
  };
  // Runs the handlers of the events `names`, one event after another, each given `arg`: what to
  // report where one failed, or null.
  const emit = async (names, arg) => {
    for (const name of names) {
      const event = name === "beforeSurvey" ? "eleventy.before" : name;
      runsLate = event === "beforeBuild" || event === "eleventy.before" ? `a \`${event}\` handler` : null;
      lostCall = null;
      try {
        await Promise.all((handlers.get(name) || []).map((fn) => fn.call(proxy, arg)));
        if (lostCall !== null) throw lostCall;
      } catch (e) {
        return handlerThrew(event, e);
      } finally {
        runsLate = null;
      }
    }
    return null;
  };
  const eventArg = (extra) => ({ directories, inputDir: directories.input, dir: resolved("dir"), ...extra });
  // The start of a build that writes, in 11ty's order: a plugin's `write` wrapper, `beforeBuild`,
  // `eleventy.before`. It happens once, when the first asks for it: the build, or the config's load
  // where a global data function has to come after it (see `done`).
  let started;
  const startBuild = (extra) =>
    (started ??= (async () => {
      // A handler may write the files that a plugin is still reading.
      await filesQuiet();
      return (await writeStep(startWrappedWrite)) ?? (await emit(["beforeBuild", "eleventy.before"], eventArg(extra))) ?? {};
    })());
  // 11ty's `emit` for those two events: handlers get the same arguments, are all started at once
  // and awaited together (its default `parallel` handler mode), `beforeBuild` before
  // `eleventy.before`. `extra` is what Brrrty knows of the build (`runMode`, `outputMode`,
  // `incremental`, and for the after events `results`).
  const runEvents = async (names, extra) => {
    // No names: the build asks whether a page's call added an `after` handler.
    if (names.length === 0) return { late: handlers.has("afterBuild") || handlers.has("eleventy.after") };
    if (names.includes("eleventy.before")) return startBuild(extra);
    const given = { ...(extra || {}) };
    if (given.results !== undefined) given.results = pagesWritten(given.results);
    const arg = eventArg(given);
    // The build's own work ends sooner than 11ty's, and what a handler or a page's call started to
    // write goes on only between calls: the last handlers must not read a file half written.
    if (names.includes("eleventy.after")) await filesWritten();
    const failed = (await emit(names, arg)) ?? (names.includes("beforeSurvey") ? null : await writeStep(finishWrappedWrite));
    if (failed !== null) return failed;
    if (names.includes("beforeSurvey")) {
      // The handlers a build runs first and this survey didn't, for doctor to name.
      const ran = new Set(handlers.get("beforeSurvey"));
      return { unrun: ["beforeBuild", "eleventy.before"].filter((event) => (handlers.get(event) || []).some((fn) => !ran.has(fn))) };
    }
    return names.includes("eleventy.after") ? { unsure: unsureText() } : {};
  };
  for (const [method, key] of Object.entries(CONFIG_DIRS)) {
    methods[method] = (dir) => {
      (values.dir ||= {})[key] = dir;
    };
  }
  // 11ty's userspace `directories` (ProjectDirectories): normalized `./x/` paths, read live.
  // Precedence: defaults, the exported `config.dir`, the set-directory calls, the returned `dir`,
  // the command line.
  const dirSources = { exported: {}, returned: {}, cli: {} };
  // Like 11ty's `setViaConfigObject`: an `undefined` key, or a falsy `input`, is skipped.
  const dirValue = (key) => {
    let out;
    for (const src of [dirSources.exported, values.dir, dirSources.returned, dirSources.cli]) {
      const v = src?.[key];
      if (v !== undefined && (key !== "input" || v)) out = v;
    }
    return out;
  };
  const norm = (...parts) => {
    let p = path.posix.normalize(path.posix.join(...parts));
    if (p === ".") return "./";
    if (!p.startsWith("/") && !p.startsWith("../")) p = `./${p}`;
    return p.endsWith("/") ? p : `${p}/`;
  };
  const input = () => norm(dirValue("input") ?? ".");
  const layoutsDir = () => {
    const v = dirValue("layouts");
    // No fallback: 11ty leaves `layouts` undefined unless a source sets it.
    return v === undefined ? undefined : norm(input(), v);
  };
  const directories = {
    get input() { return input(); },
    get inputFile() { return; },
    get inputGlob() { return; },
    get data() { return norm(input(), dirValue("data") ?? "_data"); },
    get includes() { return norm(input(), dirValue("includes") ?? "_includes"); },
    get layouts() { return layoutsDir(); },
    get output() { return norm(dirValue("output") ?? "_site"); },
  };
  const watchIgnores = new Set(old ? [] : defaultIgnores);
  // Serverless-only in 11ty (front-matter keys kept in the data cascade); a build ignores it.
  const dataFilterSelectors = new Set();
  // 11ty 3.1.8's I18n plugin, run for what it sets up in the config: the `page.lang` computed
  // data and its options. It listens for 11ty's events and adds `locale_url`, `locale_links`
  // and `locale_page`, which Brrrty runs itself (they read 11ty's content map), so those calls
  // are dropped; the plugin's own checks of its options (`defaultLanguage`) still run.
  const runI18n = (fn, options) => {
    const own = (key) => (key === "on" ? () => {} : key === "addFilter" ? () => {} : undefined);
    const wrapped = new Proxy(proxy, {
      get(t, key, recv) {
        return own(key) ?? Reflect.get(t, key, recv);
      },
    });
    fn(wrapped, options);
    const given = options && typeof options === "object" ? options : {};
    const filters = given.filters && typeof given.filters === "object" ? given.filters : {};
    i18nAdded = true;
    values.i18n = {
      // Which 11ty's behavior the plugin has: the `@11ty/eleventy` package's own export is 2.x's.
      eleventy: i18nOf2x(fn) ? 2 : 3,
      defaultLanguage: String(given.defaultLanguage),
      url: filters.url === undefined ? "locale_url" : String(filters.url),
      links: filters.links === undefined ? "locale_links" : String(filters.links),
      errorMode: given.errorMode === undefined ? "strict" : String(given.errorMode),
    };
    addNativeFilters([{ name: values.i18n.url }, { name: values.i18n.links }, { name: "locale_page" }]);
  };
  // 11ty's ConsoleLogger as a config sees it: every method writes to stderr (stdout carries the
  // worker protocol), `logWithOptions` takes a prefix like the real one.
  const writeLog = (msg) => process.stderr.write(`${msg}\n`);
  const logger = {
    log: writeLog,
    message: writeLog,
    info: writeLog,
    warn: writeLog,
    error: writeLog,
    forceLog: writeLog,
    logWithOptions({ message, prefix, type, force } = {}) {
      writeLog(prefix ? `${prefix} ${message}` : `${message}`);
    },
  };
  const loggerWas = { ...logger };
  const target = { ignores, plugins: [], dir: undefined, pathPrefix: undefined, directories, logger };
  // The members the proxy models: `get` and `has` both read these tables, so `key in
  // eleventyConfig` always agrees with `eleventyConfig[key]` (a plugin checks
  // `"getFilter" in eleventyConfig`). Any other string key still answers `get` with a recording
  // no-op, but is not `in`, as in 11ty.
  const named = {
    benchmarkManager: () => benchmark,
    ignores: () => ignores,
    htmlTransformer: () => htmlTransformer,
    // Watch-mode only: a real Set like 11ty's, so `.add()` works; nothing applies to a build.
    watchIgnores: () => watchIgnores,
    dataFilterSelectors: () => dataFilterSelectors,
    // A site's own highlighter may wrap the one before it.
    markdownHighlighter: () => findHighlighter() ?? null,
    // 11ty keeps a flat array of every format added with `addTemplateFormats`.
    templateFormatsAdded: () => values.templateFormatsAdded || [],
  };
  const modelsKey = (key) => typeof key === "string" && key !== "then" && (Object.hasOwn(methods, key) || Object.hasOwn(named, key) || CONFIG_PROPS.has(key));
  const late = {
    get event() { return eventNow; },
    get major() { return eleventyMajor(); },
    hasExtension: (name) => customExtensions.has(name),
    hasAmendments: (name) => name === "md" && markdownAmendments.length > 0,
    // Bundle 1.x keeps its own list, so 11ty may not have that one.
    hasBundle: (name) => !!values.bundles?.includes(name) && !values.bundleOptions[name].v1,
    isBrrrtys: (plugin) => {
      const fn = typeof plugin === "function" ? plugin : plugin?.configFunction;
      return typeof fn === "function" && !!(nativePlugin(fn) || packageOf(fn));
    },
  };
  // What a call of `key` does once 11ty has made its config, or undefined when nothing says.
  const afterMerge = (key, given) => {
    if (HARMLESS.has(key)) return LIVE;
    const does = Object.hasOwn(AFTER_MERGE, key) ? AFTER_MERGE[key] : undefined;
    return typeof does === "function" ? does(given, late) : does;
  };
  // Every call the config, its plugins and its handlers make comes through here, so what is late
  // is decided when a method is called, wherever the config got it from.
  const call = (key, given) => {
    const namespace = activeNamespace;
    const known = Object.hasOwn(methods, key);
    if (runsLate !== null && Object.hasOwn(LOST_BEFORE, key) && LOST_BEFORE[key](given, sentKinds)) {
      const error = new Error(`\`${key}\` called in ${runsLate} is not supported by Brrrty yet: call it in the config function or a plugin`);
      lostCall ??= error;
      throw error;
    }
    if (merged && REGISTERS.test(key)) {
      const does = afterMerge(key, given);
      if (does === COPIED) {
        // `getFilter` finds these (see `addedLate`).
        if (Object.hasOwn(CONFIG_FUNCTIONS, key)) methods[key].apply(proxy, given);
        ignoredLate.add(key);
        calls.add(key, given, namespace);
        return CHAINS.has(key) ? proxy : undefined;
      }
      if (does !== LIVE) {
        const what = `${key} (called after 11ty has made its config)`;
        // Brrrty has the list of what it refuses already: the call itself fails.
        if (sent) throw new Error(`\`${what}\` is not supported by Brrrty yet: call it in the config function or a plugin`);
        return void notedAt(what);
      }
    }
    if (!known) notedAt(key);
    const result = known ? methods[key].apply(proxy, given) : undefined;
    calls.add(key, given, namespace);
    return result;
  };
  const proxy = new Proxy(target, {
    has: (_t, key) => modelsKey(key),
    get(t, key) {
      if (typeof key === "symbol" || key === "then") return;
      if (Object.hasOwn(named, key)) return named[key]();
      if (CONFIG_PROPS.has(key)) return t[key];
      return (...given) => call(key, given);
    },
    set(t, key, value) {
      if (!CONFIG_PROPS.has(key)) notedAt(`${String(key)} = `);
      t[key] = value;
      return true;
    },
  });
  customConfig = proxy;
  i18nAdded = false;
  resolvedConfig = resolved;
  return {
    proxy,
    values,
    // The command line's `--input` and `--output` win over every other source.
    setCli(cli) {
      dirSources.cli = cli || {};
    },
    setDirSources(exported, returned) {
      dirSources.exported = exported || {};
      dirSources.returned = returned || {};
    },
    writeWrapper,
    runInitEvents,
    async runPlugins(configDir) {
      configFolder = configDir;
      await loadPackages(configDir);
      executing = true;
      pluginsStarted = true;
      calls.pluginsBegin();
      for (let i = 0; i < queue.length; i++) {
        const { namespace } = queue[i];
        activeNamespace = namespace;
        await executePlugin(queue[i], true);
      }
      // 11ty 2 never turns it off again.
      executing = eleventyMajor() === 2;
      activeNamespace = "";
    },
    // The methods `AFTER_MERGE` must have, for a test.
    registering: () => Object.keys(methods).filter((name) => REGISTERS.test(name)),
    async done(returned, writes) {
      // 11ty calls a function given to `addGlobalData` once and keeps what it returns (a function
      // stays a function: computed data is one). 1.x does before `write`, which may let a late
      // wrapper of it in. Since 2.0 that is with the data cascade, after the wrapper and the
      // `before` handlers, so a function may read what those made.
      const given = Object.entries(values.globalData || {}).filter(([, data]) => typeof data === "function");
      const callGiven = async (failed) => {
        for (const [name, data] of given) {
          runsLate = sent ? `the global data function \`${name}\`` : null;
          lostCall = null;
          try {
            values.globalData[name] = await writeWrapper.globalData(() => data());
            if (lostCall !== null) throw lostCall;
          } catch (e) {
            if (!failed(e)) throw e;
            delete values.globalData[name];
            continue;
          } finally {
            runsLate = null;
          }
          linkerGave(data, values.globalData[name]);
        }
        await linkerReads(Object.values(values.globalData || {}));
      };
      const first = writeWrapper.major() === 1;
      if (first) await callGiven(() => false);
      await findWrappedWrite(returned);
      const waits = !first && (wrappedWrite !== undefined || ["beforeBuild", "eleventy.before"].some((event) => handlers.has(event)));
      // Computed data alone is no reason to start the build here: its function gives another, which
      // 11ty calls as pages render.
      const late = writes && waits && given.some(([name]) => !name.startsWith("eleventyComputed"));
      // Nothing is written and no handler runs (`doctor`): a file one would make is missing.
      if (!first && !late) await callGiven((e) => !writes && waits && e?.code === "ENOENT");
      // Their place among the others, until `finish` has what they give.
      if (late) for (const [name] of given) values.globalData[name] = undefined;
      values.ignores = [...ignores];
      // Without the entry, 11ty reads templates in `node_modules` folders.
      values.walkNodeModules = !ignores.has(nodeModules);
      const won = filterWinners(uniquePlugins() ? [RENDER_TRANSFORMS, ...functions] : functions);
      markLosers(functions, won);
      // The plugin filters Brrrty runs that the config's own replaced, by engine.
      values.replacedFilters = Object.fromEntries(
        Object.entries(won).map(([engine, names]) => [engine, [...pluginFilterNames].filter((name) => names.has(name) && names.get(name).kind !== "nativeFilter")]),
      );
      // With nothing to run yet, a page's call may still add an `after` handler: its runner
      // goes apart from the functions the config made.
      let lateEvents;
      if (handlers.size > 0 || wrappedWrite) functions.push({ kind: "eventRunner", name: "events", fn: runEvents });
      else lateEvents = runEvents;
      if (urlTransforms.length > 0) functions.push({ kind: "urlTransformRunner", name: "urlTransforms", fn: runUrlTransforms });
      if (contentMapHandlers.length > 0) {
        functions.push({ kind: "contentMapRunner", name: "contentMap", fn: runContentMap });
        // From here on, as the config's own values cross next. A replay makes the same calls.
        if (!REPLAY_ROLE) heldByPages = new Set();
      }
      if (dateParsers.length > 0) functions.push({ kind: "dateParsingRunner", name: "dateParsing", fn: runDateParsing });
      if (preprocessors > 0) functions.push({ kind: "preprocessorRunner", name: "preprocessors", fn: runPreprocessors });
      if (markdownLibrary !== undefined || markdownAmendments.length > 0 || markdownHighlighter) {
        if (highlighterPackage) yamlWatch = watchYaml(highlighterPackage);
        functions.push({ kind: "markdownRunner", name: "markdown", fn: runMarkdown() });
        functions.push({ kind: "highlightedElsewhere", name: "markdown", fn: () => rendering.elsewhere });
      }
      if (njkEnvironment !== undefined) {
        functions.push({ kind: "njkRunner", name: "nunjucks", fn: njkRunner(njkEnvironment, functions, values) });
      }
      // A shortcode that reads `this.ctx` is given LiquidJS's `Context` by 11ty, so a template
      // that uses one renders where there is one, as with a custom tag.
      const ctxShortcodes = functions
        .filter((f) => (f.kind === "shortcode" || f.kind === "pairedShortcode") && (f.engine === "all" || f.engine === "liquid") && readsLiquidCtx(f.fn))
        .map((f) => f.name);
      if (liquidTags.length > 0 || ctxShortcodes.length > 0) {
        // As `installedEleventy` reads it; with no 11ty installed, the latest's way.
        const major = parseInt(installedEleventy(root) ?? "3", 10);
        const lib = await loadLiquidjs(major);
        if (lib === null) for (const { at } of liquidTags) unsupported.push({ method: "addLiquidTag (without the site's `liquidjs` installed, which runs the tag)", at });
        else {
          values.liquidTags = [...liquidTags.map((t) => t.name), ...ctxShortcodes];
          // 11ty 4's `setDateTimeZone` is LiquidJS's zone too, unless `timezoneOffset` is set.
          const zone = values.liquidTimezoneOffset ?? values.dateTimeZone;
          // A preprocessor may put an object of its own in each page's data, after 11ty's merge.
          writesFollowed = major >= 3 && preprocessors === 0;
          writesTracked = writesFollowed && (followAsked || liquidTags.some((t) => showsWrite(t.fn)) || functions.some((f) => ctxShortcodes.includes(f.name) && showsWrite(f.fn)));
          if (writesTracked && process.env.BRRRTY_JS_TRACE) process.stderr.write("note: what renders read is tracked\n");
          functions.push({ kind: "liquidRunner", name: "liquid", fn: liquidRunner(lib, liquidTags, functions, directories, major, zone) });
        }
      }
      if (posthtmlPlugins > 0) functions.push({ kind: "posthtmlRunner", name: "posthtml", fn: runPosthtml });
      // As 11ty's `Object.assign({}, directories)`: a folder that isn't set is there, undefined.
      sent = true;
      sentKinds = { urlTransforms: urlTransforms.length > 0, dateParsing: dateParsers.length > 0, dataExtensions: new Set(values.dataExtensions) };
      const reply = { returned, values, functions: functions.filter((f) => f.kind !== "nativeFilter"), lateEvents, unsupported, directories: { ...directories } };
      // What is left once Brrrty's copy of the reply is made, which nothing the site's code does from
      // then on changes. A replay runs no handler, as in the build.
      let begun = {};
      const finish = {
        async start() {
          if (!REPLAY_ROLE) begun = await startBuild({ runMode: "build", outputMode: "fs", incremental: false });
        },
        async globalData() {
          // The build stops at what failed, which is what to report.
          if (begun.failed) return {};
          await callGiven(() => false);
          return Object.fromEntries(given.map(([name]) => [name, values.globalData[name]]));
        },
      };
      return { reply, finish: late ? finish : null };
    },
  };
}

// 11ty's `Merge(local, exported)` (eleventy-utils `getMergedItem`): plain objects (including
// null-prototype ones) recurse, arrays concatenate, an `override:` key prefix replaces instead
// of merging, anything else: the exported value wins.
const OVERRIDE = "override:";
function isPlain(v) {
  if (v === null || typeof v !== "object") return false;
  const proto = Object.getPrototypeOf(v);
  return !proto || proto === Object.prototype;
}
function mergeItem(target, source, override) {
  // Shortcut for a frozen plain source when the target is missing: returned as is.
  if (!target && isPlain(source) && Object.isFrozen(source)) return source;
  let fromSource = false;
  if (!target && isPlain(source)) {
    // A fresh copy, so the `override:` prefixes inside get stripped too.
    target = {};
    fromSource = true;
  }
  if (Array.isArray(target) && Array.isArray(source)) return target.concat(source);
  if (isPlain(target)) {
    if (fromSource || isPlain(source)) {
      for (const key in source) {
        const clean = override && key.startsWith(override) ? key.slice(override.length) : key;
        target[clean] = mergeItem(target[key], source[key], override);
      }
    }
    return target;
  }
  return source;
}
function deepMerge(target, source) {
  // `Merge` strips the prefix from the root target's own keys, only when the target is plain.
  // A non-plain target (class instance, array) falls through `mergeItem` to the source.
  if (isPlain(target)) {
    const root = {};
    for (const key in target) {
      root[key.startsWith(OVERRIDE) ? key.slice(OVERRIDE.length) : key] = target[key];
    }
    target = root;
  }
  return mergeItem(target, source, OVERRIDE);
}
// eleventy-utils' `DeepCopy(target, source)`: the same merge without `override:` prefixes. It
// changes `target`.
function deepCopy(target, source) {
  return source ? mergeItem(target, source) : target;
}

// Calls `f` from a fresh macrotask. A call resumed after an `await` runs as a microtask, and
// `deasync` (which plugins such as eleventy-plugin-shiki-twoslash use to wait on an async
// setup) spins libuv from inside the call: promises can't settle in there while a microtask
// drain is already running, so it would never finish. 11ty calls the config from a plain
// stack too.
function fromMacrotask(f) {
  return new Promise((resolve, reject) => {
    setImmediate(() => {
      try {
        resolve(f());
      } catch (e) {
        reject(e);
      }
    });
  });
}

async function loadConfig(file, cli, writes) {
  let fn;
  let exported;
  const rec = configRecorder();
  const started = rawNow();
  try {
    fn = await rec.writeWrapper.loading(() => dynamicImportAbsolutePath(file, dataType(file)));
  } catch (e) {
    throw placeSyntaxError(e, file);
  }
  // 11ty merges an ESM `export const config = {...}` into what the function returns.
  if (fn && typeof fn === "object" && typeof fn.default === "function") {
    exported = fn.config;
    fn = fn.default;
  }
  if (typeof fn !== "function") {
    throw new Error(`The config ${relFile(file)} must export a function, as 11ty's does`);
  }
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: the config's files loaded in ${Math.round(rawNow() - started)} ms\n`);
  const ran = rawNow();
  const plainDir = (o) => (o && typeof o === "object" && o.dir && typeof o.dir === "object" ? o.dir : {});
  rec.setDirSources(plainDir(exported), {});
  rec.setCli(cli);
  let returned = await rec.writeWrapper.config(() => fn(rec.proxy), fromMacrotask);
  if (isPlain(exported)) {
    returned = deepMerge(returned || {}, exported);
  }
  // 11ty's `processPlugins` runs after the config merged, with `userConfig.pathPrefix` set to
  // the merged value (default "/"); plugins such as HtmlBasePlugin read it.
  rec.proxy.pathPrefix = (returned && returned.pathPrefix) || "/";
  // Likewise `userConfig.dir`: the defaults deep-merged with the returned and exported `dir`.
  // The set-directory calls do not touch it (11ty applies them only to `directories`).
  const merged = plainDir(returned);
  rec.proxy.dir = { input: ".", includes: "_includes", data: "_data", output: "_site", ...merged };
  rec.setDirSources(plainDir(exported), merged);
  await rec.runPlugins(path.dirname(file));
  await rec.runInitEvents(returned, file);
  const reply = await rec.done(returned, writes);
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: the config and its plugins ran in ${Math.round(rawNow() - ran)} ms\n`);
  return reply;
}
