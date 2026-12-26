// Preload for `node --require`, corpus and compat builds: seeds `Math.random`
// from BRRRTY_JS_RANDOM_SEED, so a site that picks or shuffles at random can
// write the same pages in 11ty's build as in Brrrty's. Calls from one place
// made in another order draw other numbers, so when a page's call draws one,
// Brrrty renders the pages one at a time in 11ty's order. Without the variable
// this file does nothing.
"use strict";

// A seeded `Math.random`, the same code in xtask's preload (`seed-random.cjs`)
// and Brrrty's Node worker. Each place in the code that calls it has its own
// mulberry32 stream, so calls made elsewhere (11ty's dependencies draw as they
// load) don't shift a site's numbers. `below` is the `Math.random` called.
function seededRandom(seed) {
  const streams = new Map();
  return (below) => {
    const trace = {};
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 8;
    Error.captureStackTrace(trace, below);
    const stack = String(trace.stack);
    Error.stackTraceLimit = limit;
    // The caller's file name, line and column: the two builds' folders differ.
    const frame = stack.split("\n").map((line) => /([^\/\\( ]+):(\d+:\d+)\)?$/.exec(line.replace(/\?[^:)]*/, ""))).find(Boolean);
    const place = frame ? `${frame[1]}:${frame[2]}` : "";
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
}

const raw = process.env.BRRRTY_JS_RANDOM_SEED;
if (raw !== undefined) {
  const seeded = seededRandom(raw);
  Math.random = function random() {
    return seeded(random);
  };
}
