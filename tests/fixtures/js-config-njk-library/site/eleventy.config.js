const path = require("path");
const nunjucks = require("nunjucks");

module.exports = function (eleventyConfig) {
  const env = new nunjucks.Environment(
    new nunjucks.FileSystemLoader([path.join(__dirname, "components"), path.join(__dirname, "layouts")]),
    { autoescape: false, trimBlocks: true, lstripBlocks: true },
  );
  env.addGlobal("greet", (name) => "hi " + name);
  eleventyConfig.setLibrary("njk", env);
  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase());
  return { dir: { input: "src" } };
};
