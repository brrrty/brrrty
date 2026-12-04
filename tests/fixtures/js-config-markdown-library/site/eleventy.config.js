const markdownIt = require("markdown-it");
const markdownItAnchor = require("markdown-it-anchor");

module.exports = function (eleventyConfig) {
  const md = markdownIt({ html: true, linkify: true, typographer: true }).use(markdownItAnchor, { tabIndex: false });
  eleventyConfig.setLibrary("md", md);
  eleventyConfig.amendLibrary("md", (lib) => lib.enable("code"));
  return { dir: { input: "src" } };
};
