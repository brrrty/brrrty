const fs = require("node:fs");
const path = require("node:path");

module.exports = function (eleventyConfig) {
  eleventyConfig.on("eleventy.before", ({ directories, runMode, outputMode, incremental, results }) => {
    fs.mkdirSync(directories.output, { recursive: true });
    const line = [directories.input, runMode, outputMode, incremental, typeof results].join("|");
    fs.writeFileSync(path.join(directories.output, "events-before.txt"), line + "\n");
  });
  eleventyConfig.on("eleventy.after", async ({ directories, results, runMode }) => {
    await new Promise((resolve) => setTimeout(resolve, 5));
    const rows = results.map((r) => [r.inputPath, path.relative(directories.output, r.outputPath), r.url, r.content.length].join(" "));
    rows.sort();
    fs.writeFileSync(path.join(directories.output, "events-after.txt"), runMode + "\n" + rows.join("\n") + "\n");
  });
  return { dir: { input: "src" } };
};
