const fs = require("node:fs");
const path = require("node:path");

module.exports = function (eleventyConfig) {
  const seen = [];
  eleventyConfig.on("eleventy.directories", (directories) => {
    seen.push(["directories", directories.input, directories.includes, directories.data, directories.output].join("|"));
  });
  eleventyConfig.on("eleventy.config", (cfg) => {
    seen.push(["config", cfg === eleventyConfig, typeof cfg.addFilter].join("|"));
    cfg.addFilter("fromInit", (v) => `init:${v}`);
  });
  eleventyConfig.on("eleventy.extensionmap", (map) => {
    seen.push(["extensionmap", typeof map.getExtensionsFromKey, map.getExtensionsFromKey("md").join(",")].join("|"));
  });
  eleventyConfig.on("eleventy.before", ({ directories }) => {
    fs.mkdirSync(directories.output, { recursive: true });
    fs.writeFileSync(path.join(directories.output, "init-events.txt"), seen.join("\n") + "\n");
  });
  return { dir: { input: "src" } };
};
