// @photogabble/eleventy-plugin-interlinker's computed function, which puts the pages that link to a page
// on that page's data. Where the order 11ty adds the pages in isn't known, the order check starts
// such functions in every order there may be, each in a Node of its own that makes a jsdom window for
// every page again. There is nothing in that to find for the published plugin: beside what it adds,
// which Brrrty follows, its calls share two things.
// - The links it has met, by their text. What it keeps of one follows the text and the pages' names,
//   titles and aliases, whichever page has it first. Not for a relative link, which is another page in
//   each folder, nor where the site makes the link's text or a page is shown in another.
// - The dead links, which it only prints at the end.
// So the two replays of the whole build are enough, as long as (`startsAlike`):
// - the package's files are the published ones, from before the build, and no built-in was replaced;
// - it is given no functions, and no link it found is one of those above;
// - no other function starts with it.
//
// For each page it also has jsdom parse the text, to look for `<a>`: about 9 ms for a window, in the
// build's Node and in each of the check's. In a text whose tags are all in `LINKER_PLAIN` there is none
// to find, and nothing jsdom would say, so the published plugin is told so without one (`linkerReads`).

// The hash of the names and hashes of `index.js` and `src/`.
const LINKER_PACKAGES = new Set([
  "387d5541613906b9532731781bcd7975ac0eb3c6a03dd66d2d61340a1a0df620", // 1.1.0
  "750ca9e623617ce586e94f821cd7a3cbcfaded008593ced3985b9ac653c84340", // 1.1.1
  "cc78b31049b4121bd6c338a0fbce71663954d4f1a4a1490bab9f80e8b070e3c8", // 1.1.2
]);
const LINKER = path.join("node_modules", "@photogabble", "eleventy-plugin-interlinker");
// Tags that aren't links, and that jsdom only puts in the tree: no style, script, frame or media.
const LINKER_PLAIN = "abbr|article|aside|b|blockquote|br|code|dd|del|details|div|dl|dt|em|figcaption|figure|h[1-6]|hr|i|img|ins|kbd|li|mark|ol|p|pre|q|s|section|small|span|strong|sub|summary|sup|table|tbody|td|tfoot|th|thead|tr|u|ul";
const LINKER_OTHER = new RegExp(`<(?!(?:${LINKER_PLAIN})[\\s/>])[a-z]`, "i");
const LINKER_KEY = "eleventyComputed.outboundLinks";

// By the function given to `addGlobalData`, then by the computed function it gave: the plugin.
const linkerFns = new WeakMap();
// Why its calls may follow one another, once there is a reason.
let linkerBroken = null;

// `fn`, a plugin that may be this one, has run with `options`, and `data` is the global data so far.
function linkerRan(fn, options, data) {
  const made = data?.[LINKER_KEY];
  if (typeof made !== "function" || linkerFns.has(made)) return;
  const plain = options === undefined || (isPlainObject11ty(options) && Reflect.ownKeys(options).every((k) => {
    const d = reflectOwnDescriptor(options, k);
    return "value" in d && isPlainValue(d.value);
  }));
  if (plain) linkerFns.set(made, fn);
}
function linkerGave(made, computed) {
  if (linkerFns.has(made) && typeof computed === "function") linkerFns.set(computed, linkerFns.get(made));
}

// One of its calls ended, with `links`, or undefined where it failed.
function linkerCalled(fn, links) {
  if (linkerBroken !== null || !linkerFns.has(fn)) return;
  const alike = (l) => {
    // One found as `<a href>` has no text of its own.
    const text = heldValue(l, "link");
    if (text === undefined) return heldValue(l, "isEmbed") === false;
    return typeof text === "string" && /^\[\[\s*[^\s.]/.test(text) && heldValue(l, "resolvingFnName") === "default";
  };
  try {
    if (!Array.isArray(links) || !links.every(alike)) linkerBroken = "a link that another page may mean otherwise";
  } catch {
    linkerBroken = "its links can't be read";
  }
}

// As they were before any of the site's code ran, and before the worker notes what is read with them.
const { existsSync: linkerThere, realpathSync: linkerReal, readdirSync: linkerDir, readFileSync: linkerText } = fs;

// The folder of the published plugin whose function is `fn`, or null.
async function publishedLinker(fn) {
  for (let dir = root; ; dir = path.dirname(dir)) {
    const at = path.join(dir, LINKER);
    if (linkerThere(at)) {
      const real = linkerReal(at);
      const files = ["index.js", ...linkerDir(path.join(real, "src")).map((f) => `src/${f}`)].sort();
      if (!files.every((f) => imageFrom(path.join(real, f)) !== null)) return null;
      const hash = sha256(files.map((f) => `${f} ${sha256(linkerText(path.join(real, f)))}\n`).join(""));
      if (!LINKER_PACKAGES.has(hash)) return null;
      return (await import(pathToFileURL(path.join(real, "index.js")).href)).default === fn ? real : null;
    }
    if (path.dirname(dir) === dir) return null;
  }
}

// Whether the `jsdom` that `file` loads is jsdom, not another package under its name.
function loadsJsdom(file) {
  let dir = path.dirname(createRequire(file).resolve("jsdom"));
  while (!linkerThere(path.join(dir, "package.json"))) {
    if (path.dirname(dir) === dir) return false;
    dir = path.dirname(dir);
  }
  return JSON.parse(linkerText(path.join(dir, "package.json"), "utf8")).name === "jsdom";
}

// The config has run and gave the computed functions `made`: from now on the published plugin makes a
// window only for a text that may have a link or that jsdom may have something to say of.
async function linkerReads(made) {
  try {
    for (const fn of new Set(made.map((f) => linkerFns.get(f)))) {
      const real = fn === undefined ? null : await publishedLinker(fn);
      if (real === null) continue;
      const file = path.join(real, "src", "html-link-parser.js");
      const parser = (await import(pathToFileURL(file).href)).default.prototype;
      const find = parser.find;
      // Not where the site has put a function of its own there.
      if (!linkerText(file, "utf8").includes(Function.prototype.toString.call(find)) || !loadsJsdom(file)) continue;
      parser.find = disguise(function (text, ...rest) {
        return typeof text === "string" && !LINKER_OTHER.test(text) ? [] : find.call(this, text, ...rest);
      }, find);
    }
  } catch {
    // Then it makes them all.
  }
}

// Why every order must be tried of the functions that start together; null when two are enough.
async function startsApart(handles) {
  try {
    const plugins = new Set(handles.map((h) => linkerFns.get(getHandle(h))));
    if (plugins.size !== 1 || plugins.has(undefined)) return "a function that may follow the others";
    if (linkerBroken !== null) return linkerBroken;
    if (imageBuiltIns === null || !sameShape(imageBuiltIns)) return "a built-in function was replaced";
    return (await publishedLinker([...plugins][0])) !== null ? null : "the plugin isn't a published one";
  } catch {
    return "something it uses can't be read";
  }
}
