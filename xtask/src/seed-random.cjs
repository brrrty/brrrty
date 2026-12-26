// Preload for `node --require`, corpus and compat builds: seeds `Math.random`
// and `crypto` from BRRRTY_JS_RANDOM_SEED, so a site that picks or shuffles at random can
// write the same pages in 11ty's build as in Brrrty's. Calls from one place
// made in another order draw other numbers, so when a page's call draws one,
// Brrrty renders the pages one at a time in 11ty's order. Without the variable
// this file does nothing.
"use strict";

// seeded: start
// Seeded `Math.random` and `crypto`, the same code in xtask's preload
// (`seed-random.cjs`) and Brrrty's Node worker (a test compares the two). Each
// place in the code that draws has its own mulberry32 stream, so draws made
// elsewhere (11ty's dependencies draw as they load) don't shift a site's
// numbers. `stream(below)` is the stream of the place that called `below`.
function seededStreams(seed) {
  const streams = new Map();
  const stackBelow = (below) => {
    const trace = {};
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 24;
    Error.captureStackTrace(trace, below);
    const stack = String(trace.stack);
    Error.stackTraceLimit = limit;
    return stack.split("\n").slice(1);
  };
  // This file, whose own frames are never the calling place.
  const own = /(?:at |\()([^()]+):\d+:\d+\)?$/.exec(stackBelow()[0])[1];
  // Nor are Node's, or nanoid's: a place that asks for an id is the one that draws it.
  const passed = (line) => line.includes(own) || /[( ]node:|[\\/]node_modules[\\/]nanoid[\\/]/.test(line);
  return function stream(below) {
    // The caller's file name, line and column: the two builds' folders differ.
    const frame = stackBelow(below)
      .filter((line) => !passed(line))
      .map((line) => /([^\/\\( ]+):(\d+:\d+)\)?$/.exec(line.replace(/\?[^:)]*/, "")))
      .find(Boolean);
    const place = frame ? `${frame[1]}:${frame[2]}` : "";
    return function next() {
      let a = streams.get(place);
      if (a === undefined) {
        a = 0x811c9dc5;
        for (const c of `${seed}:${place}`) a = Math.imul(a ^ c.codePointAt(0), 0x01000193) >>> 0;
      }
      a = (a + 0x6d2b79f5) >>> 0;
      streams.set(place, a);
      let t = Math.imul(a ^ (a >>> 15), a | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  };
}

// `crypto`'s random functions, giving the seeded stream of the calling place.
// Each calls the real one first, so it refuses what Node refuses.
function seedCrypto(crypto, stream) {
  const draw = (length, next) => Uint8Array.from({ length }, () => next() * 256);
  const bytesOf = (v) => (ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : new Uint8Array(v));
  // The part of `buffer` a `randomFill` call names, its offset and size in elements.
  const partOf = (buffer, offset = 0, size) => {
    const unit = buffer.BYTES_PER_ELEMENT ?? 1;
    const bytes = bytesOf(buffer);
    return bytes.subarray(offset * unit, size === undefined ? bytes.length : (offset + size) * unit);
  };
  const { randomBytes, randomFillSync, randomFill, randomUUID, randomInt } = crypto;
  const web = crypto.webcrypto;
  const getRandomValues = web.getRandomValues.bind(web);

  crypto.randomBytes = function seededBytes(size, callback) {
    const next = stream(seededBytes);
    if (typeof callback !== "function") {
      const bytes = randomBytes(size, callback);
      bytes.set(draw(bytes.length, next));
      return bytes;
    }
    let drawn;
    randomBytes(size, (error, bytes) => {
      if (!error) bytes.set(drawn);
      callback(error, bytes);
    });
    drawn = draw(size, next);
  };
  crypto.randomFillSync = function seededFillSync(buffer, offset, size) {
    const next = stream(seededFillSync);
    randomFillSync(buffer, offset, size);
    const part = partOf(buffer, offset, size);
    part.set(draw(part.length, next));
    return buffer;
  };
  crypto.randomFill = function seededFill(buffer, ...rest) {
    const next = stream(seededFill);
    const callback = rest.pop();
    if (typeof callback !== "function") return randomFill(buffer, ...rest, callback);
    let drawn;
    randomFill(buffer, ...rest, (error) => {
      if (!error) partOf(buffer, ...rest).set(drawn);
      callback(error, buffer);
    });
    drawn = draw(partOf(buffer, ...rest).length, next);
  };
  crypto.randomUUID = function seededUUID(options) {
    const next = stream(seededUUID);
    randomUUID(options);
    const bytes = Buffer.from(draw(16, next));
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    return bytes.toString("hex").replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
  };
  crypto.randomInt = function seededInt(...args) {
    const next = stream(seededInt);
    const callback = typeof args.at(-1) === "function" ? args.pop() : null;
    const checked = randomInt(...args);
    const [min, max] = args.length > 1 ? args : [0, args[0] ?? checked + 1];
    const n = min + Math.floor(next() * (max - min));
    if (callback === null) return n;
    randomInt(...args, (error) => callback(error, n));
  };
  // `node:crypto`'s own `getRandomValues` calls this one.
  web.getRandomValues = function seededValues(array) {
    const next = stream(seededValues);
    getRandomValues(array);
    const bytes = bytesOf(array);
    bytes.set(draw(bytes.length, next));
    return array;
  };
  web.randomUUID = function seededWebUUID() {
    return crypto.randomUUID();
  };
}
// seeded: end

const raw = process.env.BRRRTY_JS_RANDOM_SEED;
if (raw !== undefined) {
  const nodeModule = require("node:module");
  const { readFileSync } = require("node:fs");
  const { fileURLToPath } = require("node:url");
  const stream = seededStreams(raw);
  Math.random = function random() {
    return stream(random)();
  };
  seedCrypto(require("node:crypto"), stream);
  nodeModule.syncBuiltinESMExports();

  // Brrrty's worker makes nanoid draw each id's bytes by itself, not from a
  // pool of 128 ids' (see `withoutPool` there), so 11ty's build must too.
  const NANOID_FILE = /[\\/]node_modules[\\/]nanoid[\\/]index\.c?js$/;
  nodeModule.registerHooks?.({
    load(url, context, nextLoad) {
      const loaded = nextLoad(url, context);
      if (!url.startsWith("file:") || !NANOID_FILE.test(url)) return loaded;
      const source = String(loaded.source ?? readFileSync(fileURLToPath(url)));
      return {
        ...loaded,
        source: source
          .replace("POOL_SIZE_MULTIPLIER = 128\n", "POOL_SIZE_MULTIPLIER = 1  \n")
          .replace("if (!pool || pool.length < bytes) {", "if (true  || pool.length < bytes) {"),
      };
    },
  });
}
