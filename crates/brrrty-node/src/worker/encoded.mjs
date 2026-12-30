// The images the site's code had sharp write, for the order check: a replay that encoded them all
// again would take as long as the build did, and there is nothing in it to find.
//
// What sharp's addon writes, and says of it, follows only the options it is handed and the source.
// The build left the file there, so writing it again would put in it what it holds. A replay is
// told what the addon said instead (`madeImage`), as long as:
// - the source is a picture that names no other file (an SVG may), and is as the build found it;
// - the options are plain values, and name no other file either;
// - the file written is as the addon left it, and nothing else was encoded to its path;
// - the addon warned of nothing, which the site's code could have listened for.
// Everything the site's code does before and after still runs, and is compared.

// By key: `[file written, what it was then, what the addon said of it]`.
const encodedImages = new Map();
// By file written: the one key encoded to it, or null once there are two.
const encodedTo = new Map();
// What was set for the whole process: by function of the addon.
const encoderSet = [];
// What the addon was asked for and hasn't called back about. It works on Node's thread pool, writes
// its files itself, and Node doesn't list it (`getActiveResourcesInfo`), so it is counted here:
// 11ty's process lives until it is done and what the site's code does with it is too. `unknown`: it
// was called without a function to tell, so when it is done can't be known.
const encoding = { now: 0, unknown: false };
// How many sources were hashed (`BRRRTY_JS_TRACE`).
let encodedHashes = 0;
const encodedStat = fs.statSync;
const encodedOpen = fs.openSync;
const encodedRead = fs.readSync;
const encodedClose = fs.closeSync;
// The options that hold what the addon reads from other files, as they are when unset.
const ENCODED_ALONE = new Set(["composite", "joinChannelIn", "booleanBufferIn", "booleanFileIn", "withGainMap"]);
const ENCODED_PROFILES = new Set(["", "srgb", "p3", "cmyk"]);
const ENCODED_FILE = /\.(?:avif|gif|jpe?g|png|webp)$/i;

// JPEG, PNG, GIF, WebP and AVIF, by their first bytes.
function isPicture(b) {
  const at = (from, to) => b.toString("latin1", from, to);
  return at(0, 3) === "\xff\xd8\xff" || at(0, 4) === "\x89PNG" || at(0, 4) === "GIF8" ||
    (at(0, 4) === "RIFF" && at(8, 12) === "WEBP") || at(4, 8) === "ftyp";
}
function isPictureFile(file) {
  const b = Buffer.alloc(12);
  const fd = encodedOpen(file, "r");
  try {
    encodedRead(fd, b, 0, 12, 0);
  } finally {
    encodedClose(fd);
  }
  return isPicture(b);
}
function encodedIs(file) {
  const st = encodedStat(file, { bigint: true, throwIfNoEntry: false });
  return st?.isFile() ? `${st.dev} ${st.ino} ${st.size} ${st.mtimeNs} ${st.ctimeNs}` : null;
}

// The sources hashed last, newest first: `[copy, hash]`. A site makes several files of one, each from
// a copy of its bytes, and each is looked at before and after: comparing takes far less than hashing.
// The copies are Brrrty's own, so what the site does to its bytes shows.
// Many are made at the same time, so what is kept is limited by its size.
const sourcesHashed = [];
const SOURCES_KEPT = 256;
const SOURCE_BYTES_KEPT = 64 * 1024 * 1024;
let sourceBytes = 0;
function sourceHash(bytes) {
  const at = sourcesHashed.findIndex(([copy]) => copy.length === bytes.length && copy.equals(bytes));
  if (at !== -1) {
    const [known] = sourcesHashed.splice(at, 1);
    sourcesHashed.unshift(known);
    return known[1];
  }
  encodedHashes++;
  if (bytes.length > SOURCE_BYTES_KEPT / 4) return sha256(bytes);
  // Memory of its own, not Node's shared pool.
  const copy = Buffer.allocUnsafeSlow(bytes.length);
  bytes.copy(copy);
  const hash = sha256(copy);
  sourcesHashed.unshift([copy, hash]);
  sourceBytes += copy.length;
  while (sourcesHashed.length > SOURCES_KEPT || sourceBytes > SOURCE_BYTES_KEPT) sourceBytes -= sourcesHashed.pop()[0].length;
  return hash;
}

// All the addon's result follows, as one text; null where that can't be told.
function encodedKey(addon, options) {
  try {
    const { fileOut, input } = options;
    if (typeof fileOut !== "string" || !ENCODED_FILE.test(fileOut) || !isObject(input)) return null;
    let source;
    // Sharp's `clone()` leaves a plain `Uint8Array` of a `Buffer`.
    if (input.buffer instanceof Uint8Array) {
      const { buffer, byteOffset, byteLength } = input.buffer;
      const bytes = Buffer.from(buffer, byteOffset, byteLength);
      if (input.file || !isPicture(bytes)) return null;
      source = sourceHash(bytes);
    } else {
      if (typeof input.file !== "string" || input.file === "") return null;
      const file = path.resolve(input.file);
      const is = imageFrom(file);
      if (is === null || !isPictureFile(file)) return null;
      source = `${file} ${is}`;
    }
    const parts = [addon, path.resolve(fileOut), source, encoderSet.join()];
    const walk = (o, at) => {
      for (const k of Reflect.ownKeys(o).sort()) {
        const d = reflectOwnDescriptor(o, k);
        if (!("value" in d)) return false;
        const v = d.value;
        if (o === options && (k === "fileOut" || k === "debuglog" || k === "queueListener")) continue;
        if (o === input && (k === "file" || k === "buffer")) continue;
        if (o === options && ENCODED_ALONE.has(k)) {
          if (v && !(Array.isArray(v) && v.length === 0)) return false;
          continue;
        }
        if (k === "withIccProfile" && !ENCODED_PROFILES.has(v ?? "")) return false;
        if (typeof v === "string") {
          // Sharp's own default for tiles, which aren't made here.
          if (k !== "tileId" && !/^[\w :-]*$/.test(v)) return false;
        } else if (isObject(v)) {
          if (!(Array.isArray(v) || isPlainObject11ty(v)) || at.length > 200 || !walk(v, `${at}${k}.`)) return false;
          parts.push(`${at}${k} ${Array.isArray(v) ? `of ${v.length}` : "{}"}`);
          continue;
        } else if (!["number", "boolean", "undefined"].includes(typeof v) && v !== null) {
          return false;
        }
        parts.push(`${at}${k} ${typeof v} ${Object.is(v, -0) ? "-0" : String(v)}`);
      }
      return true;
    };
    return walk(options, "") ? sha256(JSON.stringify(parts)) : null;
  } catch {
    return null;
  }
}

// What the addon said of the image, where a replay needn't make it again.
function madeImage(key) {
  const made = key === null ? undefined : encodedImages.get(key);
  if (made === undefined) return null;
  try {
    return encodedIs(made[0]) === made[1] ? { ...made[2] } : null;
  } catch {
    return null;
  }
}

// `addon` is sharp's, from `file`. `changes` is told before it writes a file.
function watchEncoder(addon, file, changes) {
  for (const name of ["simd", "concurrency", "block"]) {
    const own = addon[name];
    if (typeof own !== "function") continue;
    addon[name] = function (...args) {
      const set = `${name} ${JSON.stringify(args)}`;
      if (args.length > 0 && encoderSet.at(-1) !== set) encoderSet.push(set);
      return own.apply(this, args);
    };
  }
  const own = addon.pipeline;
  // Every call of the addon's, whatever it is for, goes through here.
  const pipeline = function (options, done, ...more) {
    if (typeof done !== "function") {
      encoding.unknown = true;
      return own.call(this, options, done, ...more);
    }
    let ended = false;
    const end = () => {
      if (!ended) encoding.now--;
      ended = true;
    };
    encoding.now++;
    try {
      return own.call(this, options, function (...got) {
        end();
        return done.apply(this, got);
      }, ...more);
    } catch (e) {
      end();
      throw e;
    }
  };
  addon.pipeline = function (options, done, ...more) {
    if (!options?.fileOut) return pipeline.call(this, options, done, ...more);
    const key = typeof done === "function" ? encodedKey(file, options) : null;
    if (REPLAY_ROLE) {
      const info = madeImage(key);
      // Later, as the addon does, and in the order asked: the build got them as each was ready.
      if (info !== null) return void realSetImmediate(() => done(null, info));
    }
    changes("sharp");
    if (REPLAY_ROLE || typeof options.fileOut !== "string") return pipeline.call(this, options, done, ...more);
    const to = path.resolve(options.fileOut);
    encodedTo.set(to, encodedTo.has(to) && encodedTo.get(to) !== key ? null : key);
    if (key === null) return pipeline.call(this, options, done, ...more);
    let warned = false;
    const { debuglog } = options;
    // The addon takes the function as it is called.
    if (typeof debuglog === "function") {
      options.debuglog = function (...args) {
        warned = true;
        return debuglog.apply(this, args);
      };
    }
    try {
      return pipeline.call(this, options, function (...got) {
        noteEncoded(key, to, options, file, warned, got);
        return done.apply(this, got);
      }, ...more);
    } finally {
      if (typeof debuglog === "function") options.debuglog = debuglog;
    }
  };
}
function noteEncoded(key, to, options, file, warned, got) {
  const [error, info] = got;
  if (warned || error || got.length !== 2 || !isPlainObject11ty(info)) return;
  if (!Object.values(info).every((v) => typeof v === "string" || typeof v === "boolean" || Number.isFinite(v))) return;
  // The source may have changed while it was read.
  if (encodedKey(file, options) !== key) return;
  try {
    const is = encodedIs(to);
    if (is !== null) encodedImages.set(key, [to, is, { ...info }]);
  } catch {
    // Encoded again, then.
  }
}

// All of them so far, for the replays.
function encodedSoFar() {
  if (process.env.BRRRTY_JS_TRACE && encodedHashes > 0) process.stderr.write(`note: ${encodedHashes} sources of images were hashed\n`);
  return [...encodedImages].filter(([key, [to]]) => encodedTo.get(to) === key);
}
