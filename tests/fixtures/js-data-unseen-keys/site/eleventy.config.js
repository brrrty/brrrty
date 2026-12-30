const h = require("./src/_data/h.js");
module.exports = (c) => {
  c.addFilter("mark", (v) => h.mark(v));
  c.addFilter("hide", (v) => h.hide(v));
  c.addFilter("keys", (x) => Reflect.ownKeys(x).map(String).join());
  c.addFilter("src", (x) => (x.meta ? x.meta.attrs.src : "none"));
  c.addShortcode("sym", (x) => String(x[Symbol.for("r")]));
  return { dir: { input: "src", output: "_site" } };
};
