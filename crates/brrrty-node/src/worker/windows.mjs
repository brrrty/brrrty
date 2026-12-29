// jsdom's windows in the order check, cheaper. For every window jsdom makes each interface of the web
// anew (some 180 classes, `living/generated/*.js`), which takes longer than parsing a page and looking
// for its links, and a page needs few of them. A replay makes each call again, so it makes every window
// again, and so does each order that computed functions are started in.
//
// So in a replay an interface is made when something first reads it from the window, or from jsdom's
// own list of them. Its keys are there from the start, in their order. The build's own worker leaves
// jsdom as it is: what a page shows never comes from a window like this, and a function that sees a
// difference (only the descriptor of an interface nothing has read shows one) fails the check.
//
// What an interface adds is learned from the first window, which gets all of it. A window with a realm
// of its own (`runScripts`) is always left alone: scripts run in it.

const INTERFACES_FILE = /[\\/]jsdom[\\/]lib[\\/]jsdom[\\/]living[\\/]interfaces\.js$/;
const CONSTRUCTORS = "[webidl2js] constructor registry";
// By window: what is still to be made of it, by the install function.
const windowParts = new WeakMap();

// `m` has just run `file`, and jsdom hasn't made a window with it yet.
function windowsCompiled(m, file) {
  if (!REPLAY_ROLE || typeof file !== "string" || !INTERFACES_FILE.test(file)) return;
  try {
    const dir = path.join(path.dirname(file), "generated") + path.sep;
    // By the name of a class: the function that installs it.
    const byName = new Map();
    for (const name of Object.keys(nodeModule._cache)) {
      const made = name.startsWith(dir) ? nodeModule._cache[name].exports : undefined;
      const d = isObject(made) ? reflectOwnDescriptor(made, "install") : undefined;
      if (typeof d?.value === "function" && d.writable) made.install = installedLate(d.value, byName);
    }
  } catch {
    // Then jsdom makes its windows as it always does.
  }
}

const constructorsOf = (window) => {
  const symbol = Object.getOwnPropertySymbols(window).find((s) => s.description === CONSTRUCTORS);
  return symbol === undefined ? undefined : window[symbol];
};

function installedLate(install, byName) {
  // What it adds: `{ keys, listed, parent }`, or null where that isn't as expected.
  let adds;
  return function (window, names, ...rest) {
    const all = () => install.call(this, window, names, ...rest);
    if (adds === null || rest.length > 0 || window._globalProxy !== window) return all();
    if (adds === undefined) {
      adds = null;
      const before = new Set(Reflect.ownKeys(window));
      const list = constructorsOf(window);
      const listBefore = new Set(list === undefined ? [] : Reflect.ownKeys(list));
      const result = all();
      const keys = Reflect.ownKeys(window).filter((k) => !before.has(k));
      const plain = (k) => {
        const d = reflectOwnDescriptor(window, k);
        return typeof k === "string" && typeof d.value === "function" && d.writable && d.configurable && !d.enumerable;
      };
      // The first of them makes the list, which has more in it than this one's class.
      if (list === undefined || result !== undefined || keys.length === 0 || !keys.every(plain)) return result;
      const listed = Reflect.ownKeys(list).filter((k) => !listBefore.has(k));
      if (listed.length !== 1 || listed[0] !== keys[0] || list[keys[0]] !== window[keys[0]]) return result;
      const up = Object.getPrototypeOf(window[keys[0]]);
      const parent = up === Function.prototype ? null : up.name;
      if (parent !== null && window[parent] !== up) return result;
      adds = { keys, parent };
      byName.set(keys[0], install);
      return result;
    }
    putOff(window, all, install, adds, byName);
  };
}

function putOff(window, all, install, { keys, parent }, byName) {
  const list = constructorsOf(window);
  const name = keys[0];
  let parts = windowParts.get(window);
  if (parts === undefined) windowParts.set(window, (parts = new Map()));
  const getters = new Map();
  const value = (v, d) => ({ value: v, writable: true, configurable: true, enumerable: d });
  const part = {
    made: null,
    make() {
      if (part.made !== null) return part.made;
      // The class it extends, as it was made, whatever the site has put there since.
      const above = parent === null ? undefined : parts.get(byName.get(parent))?.make();
      const own = above === undefined ? undefined : reflectOwnDescriptor(window, parent);
      if (above !== undefined) defineProperty(window, parent, value(above, false));
      // A key the site has taken away, or defined itself, stays so.
      const now = keys.map((k) => reflectOwnDescriptor(window, k));
      for (const k of keys) defineProperty(window, k, value(undefined, false));
      defineProperty(list, name, value(undefined, true));
      all();
      part.made = window[name];
      keys.forEach((k, i) => {
        if (now[i] === undefined) delete window[k];
        else if (now[i].get === undefined || now[i].get !== getters.get(k)) defineProperty(window, k, now[i]);
      });
      if (above !== undefined) {
        if (own === undefined) delete window[parent];
        else defineProperty(window, parent, own);
      }
      return part.made;
    },
  };
  parts.set(install, part);
  const late = (o, k, enumerable) => {
    const get = () => {
      part.make();
      return o[k];
    };
    if (o === window) getters.set(k, get);
    const set = (v) => {
      part.make();
      o[k] = v;
    };
    defineProperty(o, k, { get, set, configurable: true, enumerable });
  };
  for (const k of keys) late(window, k, false);
  late(list, name, true);
}
