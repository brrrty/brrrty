module.exports = function (c) {
  c.addCollection("glob", (api) => api.getFilteredByGlob("src/p/*.md"));
  c.addCollection("ranks", (api) => [...new Set(api.getAll().map((p) => p.data.rank).filter(Boolean))].sort());
  c.addFilter("byRank", (list) => list.sort((a, b) => b.data.rank - a.data.rank));
  c.addFilter("up", (list) => list.sort((a, b) => a.data.rank - b.data.rank));
  c.addFilter("top", (list, n) => {
    list.sort((a, b) => b.data.rank - a.data.rank);
    return list.slice(0, n);
  });
  c.addFilter("only", (list, rank) => list.filter((p) => p.data.rank >= rank));
  c.addFilter("byN", (list) => list.sort((a, b) => a.n - b.n));
  c.addFilter("titles", (list) => list.map((p) => p.data.title).join(","));
  return { dir: { input: "src" } };
};
