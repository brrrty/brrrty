module.exports = function (config) {
  config.addFilter("getKeys", (target) => Object.keys(target));
  config.addFilter("withoutStage", (tags) => tags.filter((t) => !["all", "hidden"].includes(t)));
  config.addFilter("sortAlphabetically", (list) => (list || []).sort((b, a) => b.localeCompare(a)));
  return { dir: { input: "src" } };
};
