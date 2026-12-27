module.exports = function (eleventyConfig) {
  eleventyConfig.addPlugin(eleventyConfig.resolvePlugin("@11ty/eleventy/html-base-plugin"), {
    baseHref: "",
    extensions: "html",
  });
  return { pathPrefix: "", dir: { input: "src" } };
};
