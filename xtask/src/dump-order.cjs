// Preload for `node --require`, corpus diagnostics only: lists the pages 11ty
// adds to its collection, in the order it adds them (what `getAll()` returns),
// one `inputPath<TAB>date` per line, appended to ORDER_OUT. Without ORDER_OUT
// this file does nothing.
"use strict";

if (process.env.ORDER_OUT) {
  const { register } = require("node:module");
  const { pathToFileURL } = require("node:url");
  register(pathToFileURL(require("node:path").join(__dirname, "dump-order-hooks.mjs")).href);
}
