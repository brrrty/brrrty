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

// The hash of the names and hashes of `index.js` and `src/`.
const LINKER_PACKAGES = new Set([
  "387d5541613906b9532731781bcd7975ac0eb3c6a03dd66d2d61340a1a0df620", // 1.1.0
  "750ca9e623617ce586e94f821cd7a3cbcfaded008593ced3985b9ac653c84340", // 1.1.1
  "cc78b31049b4121bd6c338a0fbce71663954d4f1a4a1490bab9f80e8b070e3c8", // 1.1.2
]);
const LINKER = path.join("node_modules", "@photogabble", "eleventy-plugin-interlinker");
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

async function isPublishedLinker(fn) {
  for (let dir = root; ; dir = path.dirname(dir)) {
    const at = path.join(dir, LINKER);
    if (fs.existsSync(at)) {
      const real = fs.realpathSync(at);
      const files = ["index.js", ...fs.readdirSync(path.join(real, "src")).map((f) => `src/${f}`)].sort();
      if (!files.every((f) => imageFrom(path.join(real, f)) !== null)) return false;
      const hash = sha256(files.map((f) => `${f} ${sha256(fs.readFileSync(path.join(real, f)))}\n`).join(""));
      return LINKER_PACKAGES.has(hash) && (await import(pathToFileURL(path.join(real, "index.js")).href)).default === fn;
    }
    if (path.dirname(dir) === dir) return false;
  }
}

// Why every order must be tried of the functions that start together; null when two are enough.
async function startsApart(handles) {
  try {
    const plugins = new Set(handles.map((h) => linkerFns.get(getHandle(h))));
    if (plugins.size !== 1 || plugins.has(undefined)) return "a function that may follow the others";
    if (linkerBroken !== null) return linkerBroken;
    if (imageBuiltIns === null || !sameShape(imageBuiltIns)) return "a built-in function was replaced";
    return (await isPublishedLinker([...plugins][0])) ? null : "the plugin isn't a published one";
  } catch {
    return "something it uses can't be read";
  }
}
