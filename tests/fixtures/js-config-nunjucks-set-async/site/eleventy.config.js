module.exports = function (eleventyConfig) {
  eleventyConfig.addAsyncShortcode("card", async (name) => `/img/${name}.png?a=1&b=<2>`);
  return { dir: { input: "src" } };
};
