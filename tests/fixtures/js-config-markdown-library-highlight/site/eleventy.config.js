const markdownIt = require("markdown-it");
const syntaxHighlight = require("@11ty/eleventy-plugin-syntaxhighlight");

module.exports = function (eleventyConfig) {
  eleventyConfig.addPlugin(syntaxHighlight);
  eleventyConfig.setLibrary("md", markdownIt({ html: true }));
  eleventyConfig.amendLibrary("md", (lib) => lib.enable("code"));
  return { dir: { input: "src" } };
};
