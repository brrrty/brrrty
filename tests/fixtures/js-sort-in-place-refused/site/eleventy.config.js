let kept;
module.exports = function (c) {
  c.addCollection("glob", (api) => api.getFilteredByGlob("src/p/*.md"));
  c.addCollection("memo", (api) => (kept ??= api.getFilteredByGlob("src/p/*.md")));
  c.addFilter("byRank", (list) => list.sort((a, b) => b.data.rank - a.data.rank));
  c.addFilter("titles", (list) => list.map((p) => p.data.title).join(","));
  return { dir: { input: "src" } };
};
