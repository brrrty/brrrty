const fs = require("node:fs");
const path = require("node:path");

module.exports = function (eleventyConfig) {
  eleventyConfig.on("eleventy.before", ({ directories }) => {
    fs.mkdirSync(path.join(directories.input, "_data"), { recursive: true });
    fs.writeFileSync(path.join(directories.input, "_data", "made.json"), JSON.stringify({ word: "hello" }));
    fs.writeFileSync(path.join(directories.input, "gen.md"), "---\ntitle: Generated\n---\n# {{ title }} {{ made.word }}\n");
  });
  return { dir: { input: "src" } };
};
