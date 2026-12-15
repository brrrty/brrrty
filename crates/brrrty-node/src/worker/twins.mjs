// 11ty's own `slug`, `slugify` and `url` filters, run in the worker. A template that calls them
// would otherwise ask Brrrty each time (a trip across the bridge, about 0.1 ms), and a layout that
// loops over `collections.all | url` makes a build quadratic. They are Brrrty's Rust filters
// (brrrty-js eleventy.rs) in JavaScript, kept identical by `tests/twins.rs`, which runs both on
// the same inputs. The tables come from the same generated data (`twin_tables.mjs`).

const twinIsSafe = (a) => a instanceof String && a.constructor && a.constructor.name === "SafeString";

// slugify 1.6.9 with `{ replacement: "-", lower: true }`.
function twinSlug(text) {
  let out = "";
  for (const c of String(text).normalize("NFC")) {
    // A character above the BMP is two lone surrogates in JS, neither in the map, both removed.
    if (c.codePointAt(0) > 0xffff) continue;
    let piece = SLUG_CHARMAP.has(c) ? SLUG_CHARMAP.get(c) : c;
    if (piece === "-") piece = " ";
    for (const k of piece) if (/^[A-Za-z0-9\s$*_+~.()'"!:@-]$/.test(k)) out += k;
  }
  return out.replace(/^\s+|\s+$/g, "").replace(/\s+/g, "-").toLowerCase();
}

// @sindresorhus/slugify 2.2.1 with `{ decamelize: false }`.
function twinSlugify(text) {
  let s = String(text).normalize("NFC");
  for (const [key, value] of TRANSLITERATE) if (s.includes(key)) s = s.split(key).join(value);
  s = s.normalize("NFD").replace(/\p{Diacritic}/gu, "").normalize("NFC");
  s = s.toLowerCase().replace(/([a-zA-Z\d]+)'([ts])(\s|$)/g, "$1$2$3");
  return s.replace(/[^a-z\d]+/g, "-").replace(/^-|-$/g, "");
}

const twinNormalizeUrlPath = (...parts) => {
  const joined = path.posix.join(...parts);
  const trimmed = joined.replace(/\/+$/, "");
  return trimmed.length === joined.length ? joined : trimmed + "/";
};

function twinAddPathPrefix(url, prefix) {
  const normUrl = twinNormalizeUrlPath(url);
  const normRoot = twinNormalizeUrlPath("/", prefix);
  const normFull = twinNormalizeUrlPath("/", prefix, url);
  if (normUrl === "/" || normUrl === normRoot) return normRoot + (normRoot.endsWith("/") ? "" : "/");
  if (normUrl.startsWith("/")) return normFull;
  return normUrl;
}

// `URL.canParse` doesn't throw (the worker counts the errors a site's code throws, and a filter
// called in a loop would pass the limit); Node before 18.17 lacks it.
const twinIsValidUrl = (s) => {
  if (typeof URL.canParse === "function") return URL.canParse(s);
  try {
    new URL(s);
    return true;
  } catch {
    return false;
  }
};

// 11ty's `url` filter for a config whose `pathPrefix` is `configured`.
function twinUrl(configured) {
  return function (input, override) {
    const prefix = typeof override === "string" && override !== "" ? override : configured;
    if (twinIsSafe(input)) {
      const text = String(input);
      if (twinIsValidUrl(text) || text.startsWith("//")) return input;
      throw new TypeError('The "path" argument must be of type string. Received an instance of String');
    }
    if (!input) return twinAddPathPrefix("", prefix);
    if (typeof input !== "string") {
      if (twinIsValidUrl(String(input))) return input;
      throw new TypeError("url.startsWith is not a function");
    }
    if (twinIsValidUrl(input) || (input.startsWith("//") && input !== "//")) return input;
    return twinAddPathPrefix(input, prefix);
  };
}

// The twins Brrrty sent names for (`templateSetup`): a name Brrrty's table answers with 11ty's own
// is here; one a config, plugin or the i18n plugin replaced is not, and still asks Brrrty.
let twins = new Map();
function setTwins(names, pathPrefix) {
  twins = new Map();
  for (const name of names) {
    if (name === "slug") twins.set(name, twinSlug);
    else if (name === "slugify") twins.set(name, twinSlugify);
    else if (name === "url") twins.set(name, twinUrl(pathPrefix));
  }
}
