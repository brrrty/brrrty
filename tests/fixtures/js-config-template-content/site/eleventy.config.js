module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  eleventyConfig.addFilter("sizes", (list) => list.map((i) => i.content.length).join(","));
  eleventyConfig.addShortcode("first", function (list) { return list[0].templateContent; });
  return { dir: { input: "src" } };
};
