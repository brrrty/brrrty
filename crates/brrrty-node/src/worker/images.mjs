// eleventy-img's transform (a posthtml plugin) left out of the order check: running it again
// encodes the site's images again, and there is nothing in it to find.
//
// Published @11ty/eleventy-img keeps caches: of the images it made, the files it found and the
// folders it created. What it prints follows only the page's HTML, its options and the source
// images. So a pass that ran nothing else needs no replay, as long as in the whole build:
// - the package's files are the published ones, and nothing it calls was replaced;
// - its options hold no functions, and stay as they were when the calls began;
// - every source image is a file from before the build, and stays as it is;
// - nothing else uses the package, whose caches a call could then see filled or empty;
// - nothing else reads or writes the `imgAttributes` it was given: it sets their `src`.
//
// Each is looked at when a pass ends, and again when the build's calls have ended: only then
// does Brrrty drop the passes (`imagesHeld`). Anything this can't tell means they are replayed.

const IMAGE_DIR = `${path.sep}@11ty${path.sep}eleventy-img${path.sep}`;
// The hash of every file `img.js` loads of a published version, with its name (`imageCompiled`).
const IMAGE_PACKAGES = new Set([
  "be03a070409e7fc37e5196db2477363eb6e0f3d0a9cd51337e99d68e0030752f", // 6.0.0
  "f603c7ba4b7dcb234adec9b6221e9907b7f86556875881d48bb9d90ecec95257", // 6.0.1, 6.0.2
  "0525686860fecb0c820def856b3831b53f47a70a90906ca6791a87bb32cf075b", // 6.0.3
  "ec3951d4d37e865ff7c4c54ff3805f0105737e1bcb156ac52d6209382cf3e2d0", // 6.0.4
]);
// Packages whose code the transform runs, by the file that makes what it calls.
const IMAGE_USES = /[\\/](?:sharp[\\/]lib[\\/]index|posthtml[\\/]lib[\\/](?:index|api)|posthtml-(?:parser|render)[\\/](?:lib|dist)[\\/]index)\.js$/;

// By package folder: the hash of each file run.
const imageFiles = new Map();
// The text a file is run as, when it was made strict: the hash of what was written.
const imageTexts = new Map();
// By the published `eleventyImageTransformPlugin`: its package.
const imagePlugins = new WeakMap();
// By the function a page's posthtml pass runs: the package, and the options it reads.
const imageTransforms = new Map();
// What was as it should be, to compare with later: `[object, key, value or getter, setter]`.
const imageUses = [];
let imageBuiltIns = null;
// Why the passes must be replayed, once there is a reason.
let imagesBroken = null;
let imagesBegun = false;
let imagePasses = 0;
// By path: the source image as the first pass that read it found it.
const imageSources = new Map();
const imageStat = fs.statSync;
// While the worker itself looks at the options.
let imagesLooking = false;

function breakImages(why) {
  imagesBroken ??= why;
}

function imageRoot(file) {
  if (typeof file !== "string") return null;
  const at = file.lastIndexOf(IMAGE_DIR);
  return at === -1 ? null : file.slice(0, at + IMAGE_DIR.length);
}

// A file is about to run as `text`, which was `written` on disk.
function imageText(file, written, text) {
  const dir = imagesBroken === null ? imageRoot(file) : null;
  // Not the packages npm put inside it.
  if (dir === null || typeof written !== "string" || file.startsWith(`node_modules${path.sep}`, dir.length)) return;
  const hash = imageTexts.get(written) ?? sha256(written);
  if (text !== written) imageTexts.set(text, hash);
  if (!imageFiles.has(dir)) imageFiles.set(dir, new Map());
  imageFiles.get(dir).set(file.slice(dir.length).split(path.sep).join("/"), hash);
}

// By function of Brrrty's that only the build's worker puts in a package: the package's own, which a
// replay has there.
const standsFor = new WeakMap();

// By output path: the source that was first to write it, and whether it has been warned about.
const imageOutputs = new Map();

// Two different pictures can be given one output name (a `filenameFormat` without `id`): both
// are written, and which stays follows how long each takes to encode, in 11ty too.
function watchImageOutputs(Image) {
  const resize = Image?.prototype?.resize;
  if (REPLAY_ROLE || typeof resize !== "function") return;
  Image.prototype.resize = function (input) {
    const result = resize.call(this, input);
    const { src, options } = this;
    result.then((stats) => imagesWrote.set(this, writtenFiles(stats))).catch(() => {});
    // Attached to the promise handed back, so the caller waits no longer for it.
    // Version 7 is called with nothing and reads its source itself, as `rawInput`.
    if (!options.dryRun) result.then(async (stats) => noteImageOutputs(src, input || (await this.rawInput), stats)).catch(() => {});
    return result;
  };
  standsFor.set(Image.prototype.resize, resize);
}
function noteImageOutputs(src, input, stats) {
  try {
    const name = typeof src === "string" ? (/^[a-z][a-z0-9+.-]+:/i.test(src) ? src : path.resolve(src)) : src;
    for (const { outputPath } of Object.values(stats).flat()) {
      if (!outputPath) continue;
      const to = path.resolve(outputPath);
      const first = imageOutputs.get(to);
      if (first === undefined) {
        imageOutputs.set(to, { name, input, warned: false });
      } else if (!first.warned && first.name !== name && !imageBytes(first.input).equals(imageBytes(input))) {
        first.warned = true;
        const shown = (v) => (typeof v !== "string" ? "an image from a buffer" : path.isAbsolute(v) ? relFile(v) : v);
        process.stderr.write(
          `warning: two different images write \`${relFile(to)}\`: ${shown(first.name)} and ${shown(name)}. ` +
            "Only one is kept, and which one can change from build to build, with 11ty too. " +
            "Give the files different names, or put `id` in `filenameFormat`.\n",
        );
      }
    }
  } catch {
    // Only a warning: a source that can't be read again is left alone.
  }
}
// eleventy-img 7 is an ES module: its class is reached from inside `src/image.js`, by a line
// added after the last (no line moves).
const IMAGE_CLASS_FILE = /\/@11ty\/eleventy-img\/src\/image\.js$/;
function watchImageModule(url, result) {
  if (REPLAY_ROLE || result?.format !== "module" || !IMAGE_CLASS_FILE.test(url.split("?")[0])) return result;
  const { source } = result;
  if (source === null || source === undefined) return result;
  const text = typeof source === "string" ? source : Buffer.from(source).toString("utf8");
  if (!/^export default class Image\b/m.test(text)) return result;
  if (!Object.hasOwn(globalThis, "__brrrtyWatchImages")) defineProperty(globalThis, "__brrrtyWatchImages", { value: watchImageOutputs });
  return { ...result, source: `${text}\n;__brrrtyWatchImages(Image);\n` };
}

// What eleventy-img read: a path, or the bytes it fetched.
const imageBytes = (input) => (typeof input === "string" ? readFileRaw(input) : Buffer.from(input));

// `m` has just run `file`, and no other code has run since.
function imageCompiled(m, file) {
  if (typeof file !== "string") return;
  // Before the package's shape is recorded below, so the stand-in is part of it.
  if (imageRoot(file) !== null && file.slice(imageRoot(file).length) === "img.js") {
    try {
      watchImageOutputs(ownDescriptor(m, "exports")?.value?.Image);
    } catch {
      // A package that doesn't let it be watched builds as before.
    }
  }
  if (imagesBroken !== null) return;
  if (IMAGE_USES.test(file)) recordShape(ownDescriptor(m, "exports")?.value, imageUses);
  const dir = imageRoot(file);
  if (dir === null || file.slice(dir.length) !== "img.js") return;
  try {
    knowImagePackage(m, dir);
  } catch {
    // This runs inside the site's `require`, which must not see it fail.
    breakImages("its files can't be looked at");
  }
}
function knowImagePackage(m, dir) {
  const files = [...(imageFiles.get(dir) ?? [])].sort(([a], [b]) => (a < b ? -1 : 1));
  const hash = sha256(files.map(([name, h]) => `${name} ${h}\n`).join(""));
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: eleventy-img's files hash to ${hash}\n`);
  if (!IMAGE_PACKAGES.has(hash)) return;
  const uses = [];
  const made = (name) => nodeModule._cache[path.join(dir, name)]?.exports;
  for (const [name] of files) recordShape(name === "img.js" ? m.exports : made(name), uses);
  const { memCache, existsCache } = made("src/caches.js");
  // Every use of the package asks one of the two.
  for (const [cache, name] of [[memCache, "get"], [existsCache, "exists"]]) {
    const own = cache[name];
    defineProperty(cache, name, {
      value(...args) {
        if (clockPhase === "calls" && !S().imagePass) breakImages("the site's own code uses eleventy-img");
        const found = own.apply(this, args);
        return found || cache !== memCache ? found : imageAgain(args[0], (key) => own.call(this, key, args[1]));
      },
      writable: true,
      configurable: true,
      enumerable: false,
    });
    uses.push([cache, name, cache[name], undefined]);
  }
  imagePlugins.set(m.exports.eleventyImageTransformPlugin, { image: m.exports, Util: m.exports.Util, uses });
}

// The package keeps what it made by a text of all its options, and writes the `src` of the image that
// ended last into those (`imgAttributes`). So it finds a picture again only by chance, and else makes
// the same files anew: a site's logo once for every page. In a pass that is known to be the package's
// own, one from the same file with the same options is the same picture, and is given again.
//
// By source and options, without that `src`: the key the package has it by.
const imageKeys = new Map();
// By the package's `Image`: the files it wrote as it left them, once it has.
const imagesWrote = new WeakMap();

// The package has nothing by `key`, and is about to make it, unless this finds it (with `get`).
function imageAgain(key, get) {
  // With two transforms, one's options could write what the other's did.
  if (imagesBroken !== null || !imagesBegun || !S().imagePass || imageTransforms.size !== 1) return false;
  try {
    const same = sameImageKey(key);
    if (same === null) return false;
    const image = imageKeys.has(same) && get(imageKeys.get(same));
    if (image && stillWritten(imagesWrote.get(image))) return image;
    imageKeys.set(same, key);
  } catch {
    // Made again, then.
  }
  return false;
}
function sameImageKey(key) {
  const options = JSON.parse(key);
  // Not one from the network: another try may give something else.
  if (typeof options.__originalSrc !== "string" || options.sourceUrl !== undefined) return null;
  const is = imageFrom(options.__originalSrc);
  if (is === null) return null;
  delete options.htmlOptions?.imgAttributes?.src;
  return JSON.stringify([is, options]);
}
function writtenFiles(stats) {
  return Object.values(stats).flat().map(({ outputPath }) => [outputPath, encodedIs(outputPath)]);
}
// `files` is undefined while they are being written.
const stillWritten = (files) => files === undefined || files.every(([file, is]) => is !== null && encodedIs(file) === is);

// Add what `v` (a module's exports, a class, an object of functions) is made of to `out`.
function recordShape(v, out, seen = new Set()) {
  if (!isObject(v) || seen.has(v)) return;
  seen.add(v);
  const whole = typeof v === "function" || isPlainObject11ty(v) || Array.isArray(v);
  for (const k of Reflect.ownKeys(v)) {
    const d = reflectOwnDescriptor(v, k);
    if (typeof v === "function" && (k === "arguments" || k === "caller")) continue;
    if (!("value" in d)) {
      out.push([v, k, d.get, d.set]);
      continue;
    }
    // An instance's own values are its state: only the functions it holds are what it is.
    if (!whole && typeof d.value !== "function") continue;
    out.push([v, k, d.value, undefined]);
    if (k === "prototype") recordPrototype(d.value, out, seen);
    else if (k !== "constructor") recordShape(d.value, out, seen);
  }
}
function recordPrototype(proto, out, seen) {
  if (!isObject(proto) || seen.has(proto)) return;
  seen.add(proto);
  out.push([proto, null, Object.getPrototypeOf(proto), undefined]);
  for (const k of Reflect.ownKeys(proto)) {
    const d = reflectOwnDescriptor(proto, k);
    out.push([proto, k, "value" in d ? d.value : d.get, d.set]);
  }
}
function sameShape(list) {
  return list.every(([o, k, v, set]) => {
    if (k === null) return Object.getPrototypeOf(o) === v;
    const d = reflectOwnDescriptor(o, k);
    return d !== undefined && ("value" in d ? d.value : d.get) === v && d.set === set;
  });
}

// Before any of the site's code runs: the file functions and JavaScript's own.
function recordImageBuiltIns() {
  // The order check's own workers leave nothing out: Brrrty sends them only what is left.
  if (REPLAY_ROLE) return breakImages("a replay");
  imageBuiltIns = [];
  for (const o of [fs, fs.promises, path]) {
    for (const k of Object.keys(o)) {
      const d = reflectOwnDescriptor(o, k);
      if (typeof d.value === "function") imageBuiltIns.push([o, k, d.value, undefined]);
    }
  }
  for (const o of [Object, Array, String, Number, globalThis.JSON, Math, Reflect, Promise, Buffer]) {
    for (const k of Reflect.ownKeys(o)) {
      const d = reflectOwnDescriptor(o, k);
      if (typeof d.value === "function") imageBuiltIns.push([o, k, d.value, undefined]);
    }
  }
  for (const k of ["decodeURIComponent", "parseInt", "URL", "Map", "Set", "Promise", "Buffer", "Object", "JSON"]) {
    const d = reflectOwnDescriptor(globalThis, k);
    imageBuiltIns.push([globalThis, k, "value" in d ? d.value : d.get, d.set]);
  }
  for (const p of [...BUILTIN_PROTOS, URL.prototype]) recordPrototype(p, imageBuiltIns, new Set());
}

// The config runs a plugin: `added` is the functions the config had added before it.
function runImagePlugin(fn, run, functions, config) {
  const known = imagesBroken === null ? imagePlugins.get(fn) : undefined;
  if (known === undefined) return run();
  const from = functions.length;
  const result = run();
  const added = functions.slice(from);
  const passes = added.filter((f) => f.kind === "posthtml");
  const given = added.find((f) => String(f.name).endsWith("__private_eleventyImageTransformConfigurationOptions"));
  if (passes.length === 1 && given !== undefined) imageTransforms.set(passes[0].fn, { ...known, opts: given.fn(), ...config });
  else breakImages("eleventy-img's transform wasn't set up as expected");
  return result;
}

// The options as they are now: null where they hold something that could keep state.
function imageOptions(t) {
  const { opts } = t;
  if (opts.packages?.image !== t.image || opts.directories !== t.directories) return null;
  const attrs = ownDescriptor(opts, "htmlOptions")?.value?.imgAttributes;
  const out = [];
  let left = 2000;
  const walk = (o) => {
    const list = Array.isArray(o);
    if (left-- <= 0 || (!list && !isPlainObject11ty(o))) return false;
    for (const k of Reflect.ownKeys(o)) {
      if (o === opts && (k === "packages" || k === "directories" || k === "eleventyConfig")) continue;
      // Checked on its own (`watchAttributes`).
      if (attrs !== undefined && o === attrs) continue;
      const d = reflectOwnDescriptor(o, k);
      if (typeof k === "symbol" || !("value" in d) || typeof d.value === "function") return false;
      out.push(o, k, d.value);
      if (isObject(d.value) && !walk(d.value)) return false;
    }
    return true;
  };
  return walk(opts) ? out : null;
}

// Options whose results follow what the build wrote before, or that change the options.
function plainImageOptions({ opts }) {
  const formats = [opts.formats ?? []].flat().map(String).join();
  return (
    !opts.transformOnRequest && !opts.statsOnly && !opts.dryRun && opts.svgShortCircuit !== "size" &&
    (opts.returnType ?? "object") === "object" && (opts.return ?? "object") === "object" && !/heic/i.test(formats)
  );
}

// The plugin sets `src` on the `imgAttributes` object the config gave it. The object is the
// site's, so whoever else reads or writes it must be seen: its values answer through a getter.
function watchAttributes(t) {
  const attrs = t.opts.htmlOptions?.imgAttributes;
  if (attrs === undefined) return true;
  if (!isPlainObject11ty(attrs) || Reflect.ownKeys(attrs).length === 0) return false;
  // A page can read it, or the worker compares it: a getter in it would look like a change.
  if (watchedObjects.has(attrs) || sentObjects.has(attrs) || idOf.has(attrs)) return false;
  t.attrs = attrs;
  t.attrKeys = [];
  return Reflect.ownKeys(attrs).every((k) => watchAttribute(t, k));
}
function watchAttribute(t, k) {
  const d = reflectOwnDescriptor(t.attrs, k);
  if (typeof k === "symbol" || !("value" in d) || !d.writable || !d.configurable || !d.enumerable || !isPlainValue(d.value)) return false;
  let value = d.value;
  const get = () => {
    if (!imagesLooking && clockPhase === "calls" && !S().imagePass) breakImages("a function reads the `imgAttributes` eleventy-img changes");
    return value;
  };
  const set = (v) => {
    if (k !== "src" || !S().imagePass) breakImages("a function changes the `imgAttributes` eleventy-img was given");
    value = v;
  };
  defineProperty(t.attrs, k, { get, set, enumerable: true, configurable: true });
  t.attrKeys.push([t.attrs, k, get, set]);
  return true;
}
function sameAttributes(t) {
  if (t.attrs === undefined) return t.opts.htmlOptions?.imgAttributes === undefined;
  if (ownDescriptor(t.opts.htmlOptions, "imgAttributes")?.value !== t.attrs) return false;
  const keys = Reflect.ownKeys(t.attrs);
  if (keys.length === t.attrKeys.length + 1 && keys.at(-1) === "src" && !watchAttribute(t, "src")) return false;
  return keys.length === t.attrKeys.length && keys.every((k, i) => k === t.attrKeys[i][1]) && sameShape(t.attrKeys);
}

// The data has loaded, and the pages' calls begin.
function beginImages() {
  imagesBegun = true;
  if (imagesBroken !== null) return;
  if (imageTransforms.size === 0) return breakImages("no transform of eleventy-img");
  for (const t of imageTransforms.values()) {
    t.was = plainImageOptions(t) ? imageOptions(t) : null;
    if (t.was === null) return breakImages("its options hold more than plain values");
    if (!watchAttributes(t)) return breakImages("its `imgAttributes` can't be watched");
    t.dirs = `${t.directories.input}\0${t.directories.output}`;
  }
  if (!sameShape(imageBuiltIns)) breakImages("the config replaced a built-in function");
}

// After each call: the options are as they were.
function checkImageOptions() {
  if (imagesBroken !== null || !imagesBegun) return;
  imagesLooking = true;
  try {
    for (const t of imageTransforms.values()) {
      const now = imageOptions(t);
      if (now === null || !sameList(now, t.was) || !sameAttributes(t)) breakImages("a function changes its options");
    }
  } catch {
    breakImages("its options can't be read");
  }
  imagesLooking = false;
}

// The one plugin of a page's posthtml pass, when it is eleventy-img's.
function imagePass(entries) {
  if (imagesBroken !== null || !imagesBegun || entries.length !== 1 || entries[0].options !== undefined) return null;
  return imageTransforms.get(entries[0].fn) ?? null;
}

// The source images `tree` names, as the plugin finds them, or null where one isn't a local file.
function imagesIn(tree, t, inputPath) {
  const out = [];
  const visit = (nodes) => {
    for (const n of nodes) {
      if (Array.isArray(n)) {
        if (!visit(n)) return false;
        continue;
      }
      if (n === null || typeof n !== "object") continue;
      const src = n.tag === "img" ? n.attrs?.src : undefined;
      if (src && n.attrs["eleventy:ignore"] === undefined && !src.startsWith("data:")) {
        if (t.Util.isRemoteUrl(src)) return false;
        out.push(t.Util.normalizeImageSource({ input: t.directories.input, inputPath }, src, { isViaHtml: true }));
      }
      if (Array.isArray(n.content) && !visit(n.content)) return false;
    }
    return true;
  };
  try {
    return visit(tree) ? out : null;
  } catch {
    return null;
  }
}

// What a file is, if it was there before Node started and is still the same.
function imageFrom(file) {
  try {
    const st = imageStat(file);
    if (!st.isFile() || st.mtimeMs >= performance.timeOrigin || st.ctimeMs >= performance.timeOrigin) return null;
    return `${st.dev} ${st.ino} ${st.size} ${st.mtimeMs} ${st.ctimeMs}`;
  } catch {
    return null;
  }
}

// A pass ended: whether, as far as it can tell now, it needs no replay.
function imagePassEnded(t, files) {
  if (files === null) return false;
  for (const f of files) {
    const is = imageFrom(f);
    if (is === null) return false;
    if (!imageSources.has(f)) imageSources.set(f, is);
  }
  checkImageOptions();
  if (imagesBroken !== null) return false;
  imagePasses++;
  return true;
}

// The build's calls have ended: whether what every pass relied on held to the end.
function imagesHeld() {
  if (imagePasses === 0) return false;
  checkImageOptions();
  try {
    for (const t of imageTransforms.values()) {
      if (!sameShape(t.uses)) breakImages("a function of the package was replaced");
      if (t.dirs !== `${t.directories.input}\0${t.directories.output}`) breakImages("the project's folders changed");
      if (t.config.logger !== t.logger || Object.keys(t.loggerWas).some((k) => t.logger[k] !== t.loggerWas[k])) breakImages("the config has a logger of its own");
    }
    if (!sameShape(imageUses)) breakImages("a function of a package it uses was replaced");
    if (!sameShape(imageBuiltIns)) breakImages("a built-in function was replaced");
    for (const [f, was] of imageSources) if (imageFrom(f) !== was) breakImages("a source image changed");
  } catch {
    breakImages("something it uses can't be read");
  }
  if (process.env.BRRRTY_JS_TRACE && imagesBroken !== null) process.stderr.write(`note: eleventy-img's transform is run again: ${imagesBroken}\n`);
  return imagesBroken === null;
}
