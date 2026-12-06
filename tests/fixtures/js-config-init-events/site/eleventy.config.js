const fs = require("node:fs");
const path = require("node:path");

module.exports = function (eleventyConfig) {
  const seen = [];
  eleventyConfig.on("eleventy.directories", (directories) => {
    seen.push(["directories", directories.input, directories.includes, directories.data, JSON.stringify(directories, ["input", "includes"])].join("|"));
  });
  eleventyConfig.on("eleventy.config", (cfg) => {
    // 11ty hands this handler its TemplateConfig; the UserConfig is `cfg.userConfig`.
    seen.push(["config", cfg.userConfig === eleventyConfig, typeof cfg.userConfig.addFilter, cfg.getPathPrefix(), cfg.inputDir].join("|"));
  });
  eleventyConfig.on("eleventy.extensionmap", (map) => {
    seen.push(["extensionmap", typeof map.getExtensionsFromKey, ["md", "11ty.js", "nope", "foo"].map((k) => map.getExtensionsFromKey(k).join(",")).join(";")].join("|"));
  });
  eleventyConfig.addExtension("foo", { outputFileExtension: "html", compile: () => () => "" });
  eleventyConfig.on("eleventy.before", ({ directories }) => {
    fs.mkdirSync(directories.output, { recursive: true });
    fs.writeFileSync(path.join(directories.output, "init-events.txt"), seen.join("\n") + "\n");
  });
  return { dir: { input: "src" } };
};
