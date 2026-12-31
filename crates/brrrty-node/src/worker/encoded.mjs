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
//
// The build itself is told so too when the site asks for a picture it has made (11ty encodes a post's
// photos for the feed and again for the post): writing it again would leave the file as it is. Where
// the same one is on its way, the second waits for it (`encodeOnce`), unless another is asked for the
// same file in the meantime (`askedFor`).

// By key: `[file written, what it was then, what the addon said of it]`.
const encodedImages = new Map();
// By file written: the one key encoded to it, or null once there are two.
const encodedTo = new Map();
// By key: who waits for the picture that is on its way.
const encodingNow = new Map();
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

// `run` has the addon make the picture of `key`, and tells `done`. Not where the build has made it
// already. `again` makes one that waited in vain, from the options as they were.
function encodeOnce(key, to, options, done, run, again) {
  const alone = () => encodedTo.get(to) === key;
  const tell = (info) => {
    // Until then the process has something to do.
    encoding.now++;
    realSetImmediate(() => {
      encoding.now--;
      done(null, info);
    });
  };
  const info = alone() ? madeImage(key) : null;
  if (info !== null) return void tell(info);
  const waiting = encodingNow.get(key);
  if (waiting !== undefined && alone()) {
    const asked = optionsNow(options);
    encoding.now++;
    // Its callback runs for the caller that asked, not for the one it waited for.
    waiting.push(AsyncResource.bind(() => {
      encoding.now--;
      const made = alone() ? madeImage(key) : null;
      if (made !== null) tell(made);
      else again(asked);
    }));
    return undefined;
  }
  const mine = [];
  if (waiting === undefined) encodingNow.set(key, mine);
  const over = () => {
    if (encodingNow.get(key) === mine) encodingNow.delete(key);
    for (const next of mine.splice(0)) next();
  };
  try {
    return run((...got) => {
      try {
        return done(...got);
      } finally {
        over();
      }
    });
  } catch (e) {
    over();
    throw e;
  }
}
// A copy of options that have a key, which the caller can't change any more. The bytes of the source
// are the caller's own, as they are for the addon, which reads them while it works.
function optionsNow(o) {
  const copy = Array.isArray(o) ? [] : {};
  for (const k of Reflect.ownKeys(o)) {
    if (k === "length" && Array.isArray(o)) continue;
    const { value } = reflectOwnDescriptor(o, k);
    copy[k] = isObject(value) && typeof value !== "function" && !ArrayBuffer.isView(value) ? optionsNow(value) : value;
  }
  return copy;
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
    if (REPLAY_ROLE || typeof options.fileOut !== "string") {
      changes("sharp");
      return pipeline.call(this, options, done, ...more);
    }
    const to = path.resolve(options.fileOut);
    askedFor(to, key);
    const encode = (options, done) => {
      changes("sharp");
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
    if (key === null) return encode(options, done);
    return encodeOnce(key, to, options, done, (done) => encode(options, done), (asked) => encode(asked, done));
  };
}
// `key` is about to be asked of the addon for `to`. Where another was asked for that file, those who
// wait for its picture go to the addon first: held back, they would be written over this one.
function askedFor(to, key) {
  const was = encodedTo.get(to);
  if (was === undefined) return void encodedTo.set(to, key);
  if (was === key) return;
  encodedTo.set(to, null);
  // There is no key to wait for once a file has had two.
  for (const next of encodingNow.get(was)?.splice(0) ?? []) next();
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
