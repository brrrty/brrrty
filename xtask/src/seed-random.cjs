// Preload for `node --require`, corpus and compat builds: seeds `Math.random`
// from BRRRTY_JS_RANDOM_SEED, so a site that picks or shuffles at random can
// write the same pages in 11ty's build as in Brrrty's. The generator is
// mulberry32, the same as in Brrrty's Node worker. Calls made in another
// order still draw other numbers. Without the variable this file does nothing.
"use strict";

const raw = process.env.BRRRTY_JS_RANDOM_SEED;
if (raw !== undefined) {
  let a = Number(raw) >>> 0;
  Math.random = function random() {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), a | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
