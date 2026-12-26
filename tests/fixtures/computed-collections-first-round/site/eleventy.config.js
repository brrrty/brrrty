module.exports = function (c) {
  c.addCollection("posts", (api) => api.getFilteredByGlob("./src/posts/*.md"));
  c.addCollection("cats", () => ["a", "b"]);
  c.addShortcode("graph", (list) => { let n = 0; for (const p of list) n += p.date.getUTCDate(); return `graph ${n}`; });
  c.addFilter("slugme", (s) => String(s).toLowerCase());
  c.addFilter("names", (o) => (o && typeof o === "object" ? Object.keys(o).join(",") : String(o)));
  c.addFilter("urls", (l) => (Array.isArray(l) ? l.map((p) => (p && p.url) || String(p)).join(",") : String(l)));
  return { dir: { input: "src" } };
};
